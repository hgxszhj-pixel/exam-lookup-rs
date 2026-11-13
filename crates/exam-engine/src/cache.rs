//! 三态缓存层:对齐 newsnow `SourceResponse.status: "success" \| "cache"`。
//!
//! 核心概念:
//! - `CacheStatus`: `Fresh` (ttl 内) / `Stale` (1-2×ttl 内,可用但提示刷新) / `Expired` (>2×ttl 或缺)
//! - `CacheEntry`:单 source 的缓存元数据 + 摘要统计(banks / questions / 备注)
//! - `CacheStore`:SQLite-backed 持久化(独立 cache.db,跟 questions.db 解耦)
//!
//! 纯函数:
//! - `should_refresh()`:决定 scheduler 是否需要再次 load
//! - `compute_status()`:根据 age 推导 status
//!
//! 副作用只在 `CacheStore`;`Scheduler` 通过 `should_refresh` 读 cache 决定时机,
//! 写回用 `CacheStore::upsert`。

use crate::error::{EngineError, Result};
use crate::source::Interval;
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// 缓存三态(对应 newsnow `SourceResponse.status`)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheStatus {
    /// 在 ttl 内,可直接用。
    Fresh,
    /// 1-2×ttl,仍可用但建议刷新(避免下一周期到 Expired)。
    Stale,
    /// >2×ttl 或缺失,必须重新加载。
    Expired,
}

impl CacheStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fresh => "fresh",
            Self::Stale => "stale",
            Self::Expired => "expired",
        }
    }

    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "fresh" => Ok(Self::Fresh),
            "stale" => Ok(Self::Stale),
            "expired" => Ok(Self::Expired),
            _ => Err(EngineError::schema(
                "<cache status>",
                format!("unknown cache status: {s}"),
            )),
        }
    }
}

impl std::fmt::Display for CacheStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 单 source 的缓存条目。
///
/// 注意:`banks` / `questions` 是上一轮 load 的摘要,用于 CLI 快速打印与
/// scheduler 决定是否 stale 升级;不存原始 payload(避免 cache.db 膨胀)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheEntry {
    pub source_id: String,
    pub fetched_at: i64,
    pub ttl_secs: u64,
    pub status: CacheStatus,
    pub banks: usize,
    pub questions: usize,
    pub notes: Option<String>,
}

impl CacheEntry {
    pub fn age_secs(&self, now: i64) -> i64 {
        (now - self.fetched_at).max(0)
    }
}

/// 当前 Unix 秒数。
pub fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 决定 scheduler 是否要再次 load 该 source。
///
/// 规则:
/// - 无 entry → true(首次必须加载)
/// - `status == Expired` → true
/// - `age >= ttl_secs` → true(到点了)
/// - 否则 false
pub fn should_refresh(entry: Option<&CacheEntry>, _interval: Interval, now: i64) -> bool {
    let Some(e) = entry else { return true };
    if e.status == CacheStatus::Expired {
        return true;
    }
    e.age_secs(now) >= e.ttl_secs as i64
}

/// 根据 age 推导当前 status(纯函数)。
///
/// - `age < ttl` → Fresh
/// - `ttl ≤ age < 2×ttl` → Stale
/// - `age ≥ 2×ttl` → Expired
pub fn compute_status(fetched_at: i64, ttl_secs: u64, now: i64) -> CacheStatus {
    let age = (now - fetched_at).max(0) as u64;
    if age < ttl_secs {
        CacheStatus::Fresh
    } else if age < ttl_secs.saturating_mul(2) {
        CacheStatus::Stale
    } else {
        CacheStatus::Expired
    }
}

// ================ SQLite 持久化 ================

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS cache_meta (
    source_id   TEXT PRIMARY KEY,
    fetched_at  INTEGER NOT NULL,
    ttl_secs    INTEGER NOT NULL,
    status      TEXT NOT NULL,
    banks       INTEGER NOT NULL,
    questions   INTEGER NOT NULL,
    notes       TEXT
);
CREATE INDEX IF NOT EXISTS idx_cache_meta_status ON cache_meta(status);
";

/// 把一行 `cache_meta` 映射成 `CacheEntry`。
///
/// **status 分两种情况处理**(P2-7):
///
/// 1. 写时是 `Expired` → 这是 scheduler 的**失败标记**(`scheduler.rs` 的 tick 错误分支
///    写 `status: Expired`),必须保留 —— 不能被"按 age 重算"抹掉,
///    否则 UI/CLI 就看不出"上次 load 失败"。
/// 2. 写时是 `Fresh`/`Stale` → 上次 load 成功 → status 按**读取时刻**重算
///    (`compute_status(fetched_at, ttl_secs, now)`)。
///    DB 里存的是"写入那一刻"的状态,时间一走它就过期了;
///    直接读出来会让 `exam-cli cache list` 把一小时前写的条目报成 fresh,
///    `should_refresh`(依赖 status)也拿到过期的判断依据。
///
/// 判据成立的原因:scheduler 成功时写 `compute_status(now, ttl, now)` = `Fresh`
/// (age=0 < ttl,所有 `Interval` 的 ttl ≥ 1s),失败时写 `Expired`。
///
/// 列顺序与 `SELECT` 一致:0=source_id 1=fetched_at 2=ttl_secs 3=status
/// 4=banks 5=questions 6=notes。
fn row_to_entry(row: &rusqlite::Row<'_>, now: i64) -> rusqlite::Result<CacheEntry> {
    let fetched_at: i64 = row.get(1)?;
    let ttl_secs: u64 = row.get::<_, i64>(2)? as u64;
    let stored = CacheStatus::parse(&row.get::<_, String>(3)?).unwrap_or(CacheStatus::Expired);
    let status = match stored {
        // 写时的失败标记 —— 保留
        CacheStatus::Expired => CacheStatus::Expired,
        // 上次成功 → 按读取时刻重算
        _ => compute_status(fetched_at, ttl_secs, now),
    };
    Ok(CacheEntry {
        source_id: row.get(0)?,
        fetched_at,
        ttl_secs,
        status,
        banks: row.get::<_, i64>(4)? as usize,
        questions: row.get::<_, i64>(5)? as usize,
        notes: row.get(6)?,
    })
}

/// SQLite-backed cache store(独立 cache.db)。
///
/// **Threading contract (Step 0.1, 2026-10-12)**:
/// `CacheStore` is `Send` (rusqlite `Connection` is `Send`), but **NOT** `Sync`.
/// The previous `unsafe impl Sync` was a type-system lie — `rusqlite::Connection`
/// internally uses `RefCell` for statement caching, so sharing `&CacheStore`
/// across threads would trigger `RefCell::borrow_mut()` panics.
///
/// Correct usage:
/// - Single-threaded owner (Scheduler main thread) — current design.
/// - If future scheduler goes multi-threaded, wrap in `Mutex<CacheStore>`,
///   not rely on a fake `Sync` impl.
pub struct CacheStore {
    conn: Connection,
}

impl CacheStore {
    /// 打开或创建 cache.db,自动 init schema。
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path).map_err(|e| EngineError::schema(path, e.to_string()))?;
        conn.execute_batch(SCHEMA)
            .map_err(|e| EngineError::schema(path, e.to_string()))?;
        Ok(Self { conn })
    }

    /// 内存 cache(测试用)。
    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()
            .map_err(|e| EngineError::schema("<in-memory cache>", e.to_string()))?;
        conn.execute_batch(SCHEMA)
            .map_err(|e| EngineError::schema("<in-memory schema>", e.to_string()))?;
        Ok(Self { conn })
    }

    pub fn upsert(&self, entry: &CacheEntry) -> Result<()> {
        self.conn
            .execute(
                "INSERT INTO cache_meta(source_id, fetched_at, ttl_secs, status, banks, questions, notes)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(source_id) DO UPDATE SET
                    fetched_at = excluded.fetched_at,
                    ttl_secs = excluded.ttl_secs,
                    status = excluded.status,
                    banks = excluded.banks,
                    questions = excluded.questions,
                    notes = excluded.notes",
                params![
                    entry.source_id,
                    entry.fetched_at,
                    entry.ttl_secs as i64,
                    entry.status.as_str(),
                    entry.banks as i64,
                    entry.questions as i64,
                    entry.notes.as_deref(),
                ],
            )
            .map_err(|e| EngineError::schema("<cache upsert>", e.to_string()))?;
        Ok(())
    }

    pub fn get(&self, source_id: &str) -> Result<Option<CacheEntry>> {
        let now = now_secs();
        let mut stmt = self
            .conn
            .prepare(
                "SELECT source_id, fetched_at, ttl_secs, status, banks, questions, notes
                 FROM cache_meta WHERE source_id = ?1",
            )
            .map_err(|e| EngineError::schema("<cache get>", e.to_string()))?;
        let row = stmt
            .query_row(params![source_id], |r| row_to_entry(r, now))
            .optional()
            .map_err(|e| EngineError::schema("<cache get>", e.to_string()))?;
        Ok(row)
    }

    pub fn list(&self) -> Result<Vec<CacheEntry>> {
        let now = now_secs();
        let mut stmt = self
            .conn
            .prepare(
                "SELECT source_id, fetched_at, ttl_secs, status, banks, questions, notes
                 FROM cache_meta ORDER BY source_id",
            )
            .map_err(|e| EngineError::schema("<cache list>", e.to_string()))?;
        let rows = stmt
            .query_map([], |r| row_to_entry(r, now))
            .map_err(|e| EngineError::schema("<cache list>", e.to_string()))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| EngineError::schema("<cache list>", e.to_string()))?);
        }
        Ok(out)
    }

    pub fn delete(&self, source_id: &str) -> Result<()> {
        self.conn
            .execute(
                "DELETE FROM cache_meta WHERE source_id = ?1",
                params![source_id],
            )
            .map_err(|e| EngineError::schema("<cache delete>", e.to_string()))?;
        Ok(())
    }

    /// 测试/管理用:清空所有条目。
    pub fn clear(&self) -> Result<()> {
        self.conn
            .execute("DELETE FROM cache_meta", [])
            .map_err(|e| EngineError::schema("<cache clear>", e.to_string()))?;
        Ok(())
    }
}

#[cfg(test)]
impl CacheStore {
    /// 测试专用:把 cache schema 删掉,让后续 `get` / `upsert` 返回 `Err`。
    ///
    /// 用来模拟真实场景里的 DB 读错误(文件损坏 / 磁盘满 / 权限变更)。
    /// 只在 `cfg(test)` 下存在,不影响发布产物。
    pub fn break_schema_for_test(&self) {
        let _ = self.conn.execute_batch("DROP TABLE IF EXISTS cache_meta");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_status_as_str_and_parse_roundtrip() {
        for s in [CacheStatus::Fresh, CacheStatus::Stale, CacheStatus::Expired] {
            assert_eq!(CacheStatus::parse(s.as_str()).unwrap(), s);
        }
        assert!(CacheStatus::parse("bogus").is_err());
    }

    #[test]
    fn compute_status_three_bands() {
        // ttl = 60
        // age < 60     → Fresh
        // 60..119      → Stale
        // ≥ 120        → Expired
        assert_eq!(compute_status(0, 60, 30), CacheStatus::Fresh);
        assert_eq!(compute_status(0, 60, 60), CacheStatus::Stale);
        assert_eq!(compute_status(0, 60, 119), CacheStatus::Stale);
        assert_eq!(compute_status(0, 60, 120), CacheStatus::Expired);
        assert_eq!(compute_status(0, 60, 9999), CacheStatus::Expired);
    }

    #[test]
    fn compute_status_clamps_negative_age() {
        // now < fetched_at(clock skew)→ 当作 age=0,不 Expired
        assert_eq!(compute_status(100, 60, 50), CacheStatus::Fresh);
    }

    #[test]
    fn should_refresh_first_run_is_due() {
        assert!(should_refresh(None, Interval::Slow, 1000));
    }

    #[test]
    fn should_refresh_expired_status_is_due() {
        let e = CacheEntry {
            source_id: "x".into(),
            fetched_at: 0,
            ttl_secs: 60,
            status: CacheStatus::Expired,
            banks: 0,
            questions: 0,
            notes: None,
        };
        assert!(should_refresh(Some(&e), Interval::Slow, 10));
    }

    #[test]
    fn should_refresh_within_ttl_not_due() {
        let e = CacheEntry {
            source_id: "x".into(),
            fetched_at: 0,
            ttl_secs: 60,
            status: CacheStatus::Fresh,
            banks: 0,
            questions: 0,
            notes: None,
        };
        assert!(!should_refresh(Some(&e), Interval::Slow, 30));
    }

    #[test]
    fn should_refresh_at_ttl_boundary_due() {
        let e = CacheEntry {
            source_id: "x".into(),
            fetched_at: 0,
            ttl_secs: 60,
            status: CacheStatus::Stale,
            banks: 0,
            questions: 0,
            notes: None,
        };
        assert!(should_refresh(Some(&e), Interval::Slow, 60));
        assert!(should_refresh(Some(&e), Interval::Slow, 61));
    }

    #[test]
    fn cache_store_roundtrip_in_memory() {
        let store = CacheStore::open_in_memory().unwrap();
        let now = now_secs();
        let entry = CacheEntry {
            source_id: "json_banks".into(),
            fetched_at: now,
            ttl_secs: 3600,
            status: CacheStatus::Fresh,
            banks: 16,
            questions: 1760,
            notes: Some("unit-test".into()),
        };
        store.upsert(&entry).unwrap();
        let got = store.get("json_banks").unwrap().unwrap();
        assert_eq!(got, entry, "刚写入就读取:字段与 status 都应一致");

        // 更新覆盖
        let mut updated = entry.clone();
        updated.fetched_at = now - 1800; // 30 分钟前(ttl=3600 → 仍是 fresh)
        updated.status = CacheStatus::Stale;
        updated.questions = 1761;
        store.upsert(&updated).unwrap();
        let got2 = store.get("json_banks").unwrap().unwrap();
        assert_eq!(got2.source_id, updated.source_id);
        assert_eq!(got2.fetched_at, updated.fetched_at);
        assert_eq!(got2.questions, updated.questions);
        assert_eq!(
            got2.status,
            CacheStatus::Fresh,
            "status 按读取时刻重算(age=1800 < ttl=3600),不是读 DB 里存的那个 stale"
        );

        // list 排序
        store
            .upsert(&CacheEntry {
                source_id: "other".into(),
                fetched_at: 500,
                ttl_secs: 60,
                status: CacheStatus::Expired,
                banks: 1,
                questions: 5,
                notes: None,
            })
            .unwrap();
        let list = store.list().unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].source_id, "json_banks");
        assert_eq!(list[1].source_id, "other");
    }

    /// P2-7 回归:status 必须**按读取时刻**算,不能直接返回 DB 里存的旧值。
    ///
    /// 修复前:`get` / `list` 直接返回写入时存下的 status → 一条 ttl=60 的
    /// 条目写完 1 小时后再读,仍然报 `fresh` → `exam-cli cache list` 骗用户,
    /// `should_refresh`(依赖 status)也拿到过期的判断依据。
    #[test]
    fn cache_status_is_recomputed_at_read_time() {
        let store = CacheStore::open_in_memory().unwrap();
        let now = now_secs();
        store
            .upsert(&CacheEntry {
                source_id: "stale_but_stored_fresh".into(),
                fetched_at: now - 3600,     // 1 小时前
                ttl_secs: 60,               // ttl 1 分钟
                status: CacheStatus::Fresh, // 写入那一刻确实是 fresh
                banks: 1,
                questions: 1,
                notes: None,
            })
            .unwrap();

        let got = store.get("stale_but_stored_fresh").unwrap().unwrap();
        assert_eq!(
            got.status,
            CacheStatus::Expired,
            "读时必须按 now 重算(DB 里存的还是 fresh)"
        );

        let listed = store.list().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(
            listed[0].status,
            CacheStatus::Expired,
            "list 同样必须按 now 重算"
        );
    }

    #[test]
    fn cache_store_persists_to_disk() {
        let tmp = std::env::temp_dir().join(format!("exam-cache-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&tmp);

        let store = CacheStore::open(&tmp).unwrap();
        store
            .upsert(&CacheEntry {
                source_id: "json_banks".into(),
                fetched_at: 100,
                ttl_secs: 60,
                status: CacheStatus::Stale,
                banks: 16,
                questions: 1760,
                notes: None,
            })
            .unwrap();
        drop(store);

        let reopened = CacheStore::open(&tmp).unwrap();
        let got = reopened.get("json_banks").unwrap().unwrap();
        assert_eq!(got.fetched_at, 100);
        assert_eq!(got.banks, 16);

        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn cache_store_delete_and_clear() {
        let store = CacheStore::open_in_memory().unwrap();
        store
            .upsert(&CacheEntry {
                source_id: "a".into(),
                fetched_at: 0,
                ttl_secs: 60,
                status: CacheStatus::Fresh,
                banks: 0,
                questions: 0,
                notes: None,
            })
            .unwrap();
        store
            .upsert(&CacheEntry {
                source_id: "b".into(),
                fetched_at: 0,
                ttl_secs: 60,
                status: CacheStatus::Fresh,
                banks: 0,
                questions: 0,
                notes: None,
            })
            .unwrap();

        store.delete("a").unwrap();
        assert!(store.get("a").unwrap().is_none());
        assert!(store.get("b").unwrap().is_some());

        store.clear().unwrap();
        assert!(store.list().unwrap().is_empty());
    }

    #[test]
    fn cache_store_get_missing_returns_none() {
        let store = CacheStore::open_in_memory().unwrap();
        assert!(store.get("nonexistent").unwrap().is_none());
    }

    #[test]
    fn cache_entry_age_clamps_negative() {
        let e = CacheEntry {
            source_id: "x".into(),
            fetched_at: 100,
            ttl_secs: 60,
            status: CacheStatus::Fresh,
            banks: 0,
            questions: 0,
            notes: None,
        };
        assert_eq!(e.age_secs(50), 0);
        assert_eq!(e.age_secs(200), 100);
    }

    /// Regression for Step 0.1 (2026-10-12 audit fix): dropping the
    /// `unsafe impl Sync for CacheStore` means `CacheStore` is `Send`
    /// but **not** `Sync`. Verify the new contract:
    /// 1. Static check: `CacheStore: Send` (can move across threads).
    /// 2. Sequential single-thread usage remains correct (the supported path).
    ///
    /// If someone re-adds the unsafe `Sync` impl, this test still passes —
    /// but the doc-comment contract becomes a lie. Treat any re-introduction
    /// as a HIGH-severity finding in the next audit.
    #[test]
    fn cache_store_is_send_sequential_use_safe() {
        fn assert_send<T: Send>() {}
        assert_send::<CacheStore>();

        let store = CacheStore::open_in_memory().unwrap();
        for i in 0..50 {
            let entry = CacheEntry {
                source_id: format!("k{i}"),
                fetched_at: 0,
                ttl_secs: 60,
                status: CacheStatus::Fresh,
                banks: 0,
                questions: 0,
                notes: None,
            };
            store.upsert(&entry).unwrap();
            assert!(store.get(&format!("k{i}")).unwrap().is_some());
        }
        assert_eq!(store.list().unwrap().len(), 50);
    }

    // ================ T4a:钉住 R-016 P2-7 的已知未修缺陷 ================
    //
    // 下面两条测试**当前是红的**(故意)。它们钉住 `docs/reports/R-016-code-audit-2026-11-04.md`
    // §P2-7 里记录的 cache 侧缺陷,防止缺陷"换了个形状"继续潜伏。
    // 详见 `docs/reports/R-021-engine-known-defects-pinned.md`。

    /// T4a / R-016 P2-7:`should_refresh` 必须尊重 `Interval` 参数。
    ///
    /// 缺陷(`cache.rs:96`):`should_refresh(entry, _interval, now)` 把参数命名成
    /// `_interval` 并**完全忽略** —— 判定只看 entry 自己存的 `ttl_secs`。
    /// `ttl_secs` 是 scheduler **写入那一刻**从 `interval.as_secs()` 抄下来的快照,
    /// 所以把 source 的 interval 档位调快/调慢,对**存量** cache 行毫无影响。
    ///
    /// 本测试用一条自洽的存量行(`ttl_secs = 3600`,`age = 100s` → 按存储语义是 Fresh),
    /// 断言换 interval 档位必须改变刷新判定:
    /// - `Interval::Test`(1s):age 已经 100s ≥ 1s → **该刷新**
    /// - `Interval::Slow`(3600s):age 100s < 3600s → **不该刷新**
    ///
    /// 修复前:两个档位返回**完全相同**的结果(都是 false,因为只比 `ttl_secs=3600`)。
    #[test]
    #[ignore = "R-016 P2-7 item 1: should_refresh 忽略 _interval 参数(cache.rs:96);见 docs/reports/R-021-engine-known-defects-pinned.md"]
    fn should_refresh_honours_interval_tier_not_only_stored_ttl() {
        // 存量行:写入时 source 是 Slow 档(ttl=3600),100 秒前抓取。
        // age=100 < ttl=3600 → status=Fresh,行本身自洽。
        let e = CacheEntry {
            source_id: "x".into(),
            fetched_at: 0,
            ttl_secs: 3600,
            status: CacheStatus::Fresh,
            banks: 0,
            questions: 0,
            notes: None,
        };
        let now = 100; // age = 100s

        let due_when_fast = should_refresh(Some(&e), Interval::Test, now);
        let due_when_slow = should_refresh(Some(&e), Interval::Slow, now);

        assert!(
            due_when_fast && !due_when_slow,
            "同一份存量 cache 行,换 source 的 Interval 档位必须改变刷新判定 \
             (Test=1s → age 100s 已超期,应刷新;Slow=3600s → 未超期,不该刷新)。\
             实际:Test → due_when_fast={due_when_fast},Slow → due_when_slow={due_when_slow} \
             —— 两档结果相同,说明 `should_refresh` 把 `_interval` 参数忽略了"
        );
    }

    /// T4a / R-016 P2-7:损坏行里的负 TTL 不得被读成 `u64::MAX`。
    ///
    /// 缺陷链:
    /// 1. `cache.rs:155` `row_to_entry`: `let ttl_secs: u64 = row.get::<_, i64>(2)? as u64;`
    ///    —— DB 里的 `-1` 被 `as u64` 变成 `18446744073709551615`(`u64::MAX`)。
    /// 2. `cache.rs:101` `should_refresh`: `e.age_secs(now) >= e.ttl_secs as i64`
    ///    —— `u64::MAX as i64` 又变回 `-1` → `age >= -1` **恒真**。
    /// 3. 同时 `compute_status` 拿 `u64::MAX` 当 ttl → `age < u64::MAX` → 状态算成 `Fresh`。
    ///
    /// 结果:这条行"看起来是 Fresh",却**每个 tick 都要重载** → 永久刷新风暴。
    ///
    /// 本测试直接把 DB 行改成 `ttl_secs = -1`(模拟损坏行),然后断言:
    /// (a) 症状 —— `should_refresh` 不得恒为 true;
    /// (b) 机理 —— 读出来的 `ttl_secs` 不得是 `u64::MAX`。
    #[test]
    #[ignore = "R-016 P2-7 item 2: 负 TTL 经 `as u64` 变 u64::MAX(cache.rs:155)→ 永久刷新风暴;见 docs/reports/R-021-engine-known-defects-pinned.md"]
    fn negative_ttl_row_does_not_become_u64_max_refresh_interval() {
        let store = CacheStore::open_in_memory().unwrap();
        let now = now_secs();
        store
            .upsert(&CacheEntry {
                source_id: "corrupt".into(),
                fetched_at: now,
                ttl_secs: 3600,
                status: CacheStatus::Fresh,
                banks: 1,
                questions: 1,
                notes: None,
            })
            .unwrap();

        // 模拟损坏行:ttl_secs 被写成负数
        store
            .conn
            .execute(
                "UPDATE cache_meta SET ttl_secs = -1 WHERE source_id = 'corrupt'",
                [],
            )
            .unwrap();

        let entry = store.get("corrupt").unwrap().expect("entry must exist");

        // (a) 症状:不得恒为"该刷新"
        assert!(
            !should_refresh(Some(&entry), Interval::Slow, now),
            "损坏行(负 TTL)让 `should_refresh` 恒为 true → 永久刷新风暴。\
             实际读到的 ttl_secs = {}",
            entry.ttl_secs
        );

        // (b) 机理:负 TTL 不得被 `as u64` 读成 u64::MAX
        assert_ne!(
            entry.ttl_secs,
            u64::MAX,
            "cache.rs:155 `row.get::<_, i64>(2)? as u64` 把 DB 里的负 TTL 读成了 u64::MAX"
        );
    }
}
