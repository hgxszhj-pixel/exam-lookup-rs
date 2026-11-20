# R-021 — engine 侧 6 项已知未修缺陷:钉住(全部 pinned red)

**Ticket**:T4a(见 `docs/plans/2026-11-13-blind-spot-hunt.md` §T4a)
**基线**:`blind-spot-hunt-2026-11-13` @ `545d6cb`(其上叠 `f4735c7` 的 18 个 commit)
**分支**:`ticket/T4a-engine-pins`
**来源**:`docs/reports/R-016-code-audit-2026-11-04.md` §P2-7(引擎细节)+ §P2-9(测试盲区)
**日期**:2026-11-13
**工具链**:`rustc 1.99.1` / `cargo 1.99.1`(与 `rust-toolchain.toml` 一致)

> ⚠ **本报告已被 [`R-027`](./R-027-engine-hygiene.md) 取代(2026-11-16)。**
>
> 下面 §0 的「已修复:0 项 / 6 条 pinned red」是 **2026-11-13 当时**的快照,**保留原样**以记录历史。
> 现状(2026-11-20 实测):
> - 全仓 `#[ignore]` **0 个** —— 6 条 pinned 用例**全部转成常跑并通过**。
> - 其中 **2 条被真的修掉**(不只是解除钉红):LIKE 兜底 score 改成 `-1000.0` 哨兵
>   (`crates/exam-engine/src/search.rs:69`)、`EngineError` 新增 `from_source` 保住类型化 source
>   (`crates/exam-engine/src/error.rs:85`)。其余 4 条由 R-027 的引擎卫生修复带绿。
> - item 5 的用例**改名**:`engine_error_other_keeps_typed_source_so_downcast_can_recover_it`
>   → `engine_error_from_source_keeps_typed_source_so_downcast_can_recover_it`
>   (`crates/exam-engine/src/error.rs:131`)。
> - 因此 §5「复现命令」里的 `-- --ignored` 现在**跑不出任何东西**(0 条 ignored)。

---

## 0. 结论摘要

| # | 缺陷 | 位置 | 测试 | 处置 |
|---|---|---|---|---|
| 1 | `should_refresh` 忽略 `_interval` 参数 | `crates/exam-engine/src/cache.rs:96` | `cache::tests::should_refresh_honours_interval_tier_not_only_stored_ttl` | **PINNED red** |
| 2 | 负 TTL → `u64::MAX` → 永久刷新风暴 | `crates/exam-engine/src/cache.rs:155`(+`:101` `:110`) | `cache::tests::negative_ttl_row_does_not_become_u64_max_refresh_interval` | **PINNED red** |
| 3 | poisoned mutex `.expect` → 调度线程 panic | `crates/exam-engine/src/scheduler.rs:132` `:197` `:228` | `scheduler::tests::poisoned_cache_mutex_must_not_panic_the_scheduler` | **PINNED red** |
| 4 | DB 读错误被 `.ok().flatten()` 吞掉 | `crates/exam-engine/src/scheduler.rs:134` | `scheduler::tests::cache_read_error_is_surfaced_instead_of_being_swallowed` | **PINNED red** |
| 5 | `EngineError::other(String)` 压平类型化错误 | `crates/exam-engine/src/error.rs:35` | `error::tests::engine_error_other_keeps_typed_source_so_downcast_can_recover_it` | **PINNED red** |
| 6 | LIKE 兜底 score 硬编码 `0.0`,排在负 bm25 之上 | `crates/exam-engine/src/search.rs:193`(+`:276`) | `search::tests::like_fallback_score_never_outranks_fts_relevance_score` | **PINNED red** |

**已修复:0 项。已钉住(pinned red):6 项。**

> ⚠ **这条结论已被 [`R-027`](./R-027-engine-hygiene.md) 取代** —— 6 条现在全部转成常跑并通过
> (2 条真修 + 4 条被引擎卫生修复带绿),`#[ignore]` 全仓 0 个。详见本报告顶部的取代说明。

### 为什么 6 项全部 pinned 而不是就地修掉

T4a 的定位是「钉住已知未修」,修复属于**下一轮**(见计划 §3 的 ticket 图:修复排期不在 T4a)。
逐条评估「是否便宜且正确地可修」后,6 项**全部属于设计变更**,在 T4a 内就地修会越过本 ticket 的边界
(改 `Scheduler` 公开 API / 改 cache 契约 / 改 `EngineError` 形态),因此一律按仓库既有模式
「写红测试 → 实跑确认能红 → 加 `#[ignore]` + 说明 → 把失败输出记进本报告」钉住。

逐项的「为什么不是一行修复」见 §2 每条的 *修复所需变更* 小节。

---

## 1. 交付物

| 文件 | 变更 |
|---|---|
| `crates/exam-engine/src/cache.rs` | +116 行:2 条 pinned 测试 + 1 个 `#[cfg(test)]` 测试专用 seam `CacheStore::break_schema_for_test`(`cache.rs:294`) |
| `crates/exam-engine/src/scheduler.rs` | +93 行:2 条 pinned 测试 |
| `crates/exam-engine/src/error.rs` | +46 行:1 条 pinned 测试(error.rs 此前**零测试**,R-016 P2-9 点名的盲区) |
| `crates/exam-engine/src/search.rs` | +35 行:1 条 pinned 测试 |
| `docs/reports/R-021-engine-known-defects-pinned.md` | 本文件(新建) |

**未触碰**(其它 implementer 拥有):`perf_budget.rs` / `benches/perf.rs` / `.github/workflows/ci.yml` /
`scripts/**` / `crates/exam-app/**` / `crates/exam-cli/**` / 计划文档。

### 新增的测试 seam

`cache.rs:288-297` 新增 `#[cfg(test)] impl CacheStore`:

```rust
#[cfg(test)]
impl CacheStore {
    /// 测试专用:把 cache schema 删掉,让后续 `get` / `upsert` 返回 `Err`。
    pub fn break_schema_for_test(&self) {
        let _ = self.conn.execute_batch("DROP TABLE IF EXISTS cache_meta");
    }
}
```

用途:item 4 需要让 `CacheStore::get` 真的返回 `Err`(模拟 DB 读错误)。
`#[cfg(test)]` 保证它**不进发布产物**;`cfg(test)` 在整个 crate 的单测编译里生效,
因此 `scheduler.rs` 的 `#[cfg(test)] mod tests` 也能用它。
`cache.rs` 自己的测试(item 2)则直接用同模块可见的私有字段 `store.conn` 写损坏行。

---

## 2. 逐项明细

### Item 1 — `should_refresh` 忽略 `Interval` 参数

**缺陷位置**:`crates/exam-engine/src/cache.rs:96`

```rust
pub fn should_refresh(entry: Option<&CacheEntry>, _interval: Interval, now: i64) -> bool {
    let Some(e) = entry else { return true };
    if e.status == CacheStatus::Expired { return true; }
    e.age_secs(now) >= e.ttl_secs as i64      // ← 只看 entry 自带的 ttl 快照
}
```

参数被命名为 `_interval` 并**完全未使用**。判定只看 `entry.ttl_secs`,而 `ttl_secs` 是 scheduler
**写入那一刻**从 `interval.as_secs()` 抄下来的快照 → 改 source 的 interval 档位对**存量** cache 行
毫无影响(R-016 P2-7 原文:「改 source 的 interval 对存量行无效」)。

**测试**:`cache::tests::should_refresh_honours_interval_tier_not_only_stored_ttl`
(`crates/exam-engine/src/cache.rs:600`)

用一条自洽的存量行(`ttl_secs = 3600`、`fetched_at = 0`、`now = 100` → age=100 < ttl=3600 → Fresh),
断言**换 interval 档位必须改变刷新判定**:`Interval::Test`(1s)应刷新、`Interval::Slow`(3600s)不应刷新。
status 刻意取 `Fresh`(非 `Expired`),以排除 `should_refresh` 里 `Expired` 短路分支的干扰 ——
否则测的就不是「忽略 `_interval`」这个缺陷了。

**捕获的失败输出**:

```
---- cache::tests::should_refresh_honours_interval_tier_not_only_stored_ttl stdout ----

thread 'cache::tests::should_refresh_honours_interval_tier_not_only_stored_ttl' (34257023) panicked at crates/exam-engine/src/cache.rs:617:9:
同一份存量 cache 行,换 source 的 Interval 档位必须改变刷新判定 (Test=1s → age 100s 已超期,应刷新;Slow=3600s → 未超期,不该刷新)。实际:Test → due_when_fast=false,Slow → due_when_slow=false —— 两档结果相同,说明 `should_refresh` 把 `_interval` 参数忽略了
```

**为什么不是一行修复**:只把 `e.ttl_secs` 换成 `interval.as_secs()` **不够**。
`should_refresh` 在比较之前先短路 `if e.status == CacheStatus::Expired { return true }`,
而 `status` 是 `row_to_entry`(`cache.rs:153-172`)在**读库时**用 `compute_status(fetched_at, ttl_secs, now)`
重算的 —— 用的仍是**存量** `ttl_secs`。也就是说:存量行一旦 age 超过旧 ttl,status 就是 `Expired`,
`should_refresh` 直接返回 `true`,`interval` 根本没机会起作用。
要让 interval 真正「活」起来,必须把 live interval 一路传到 cache 读路径(`row_to_entry` /
`CacheStore::get` 目前是**纯 DB 读**,不知道调用方是哪个 source)—— 这是 cache 契约变更,不是一行改动。

---

### Item 2 — 负 TTL 经 `as u64` 变 `u64::MAX` → 永久刷新风暴

**缺陷位置**:`crates/exam-engine/src/cache.rs:155`(`row_to_entry`),串联 `:101`(`should_refresh`)与 `:110`(`compute_status`)

```rust
// cache.rs:155
let ttl_secs: u64 = row.get::<_, i64>(2)? as u64;   // DB 里的 -1 → 18446744073709551615
// cache.rs:101
e.age_secs(now) >= e.ttl_secs as i64                  // u64::MAX as i64 → -1 → age >= -1 恒真
// cache.rs:110
let age = (now - fetched_at).max(0) as u64;           // age < u64::MAX → status 被算成 Fresh
```

缺陷链:损坏行的 `ttl_secs = -1` → 读成 `u64::MAX` → `should_refresh` 里 `u64::MAX as i64` 又变回 `-1`
→ `age >= -1` **恒真**;同时 `compute_status` 拿 `u64::MAX` 当 ttl → 状态算成 `Fresh`。
结果是这条行**看起来是 Fresh,却每个 tick 都要重载** → 永久刷新风暴。

**测试**:`cache::tests::negative_ttl_row_does_not_become_u64_max_refresh_interval`
(`crates/exam-engine/src/cache.rs:642`)

先 `upsert` 一条正常行,再直接写 `UPDATE cache_meta SET ttl_secs = -1` 模拟损坏行,
然后断言 (a) 症状:`should_refresh` 不得恒为 true;(b) 机理:读出的 `ttl_secs` 不得是 `u64::MAX`。

**捕获的失败输出**:

```
---- cache::tests::negative_ttl_row_does_not_become_u64_max_refresh_interval stdout ----

thread 'cache::tests::negative_ttl_row_does_not_become_u64_max_refresh_interval' (34257022) panicked at crates/exam-engine/src/cache.rs:669:9:
损坏行(负 TTL)让 `should_refresh` 恒为 true → 永久刷新风暴。实际读到的 ttl_secs = 18446744073709551615
```

**为什么不是一行修复**:负 TTL 是**损坏数据**,「它应该变成什么」没有唯一正确答案 ——
clamp 到 0 → `compute_status` 判 `Expired` → 仍然每 tick 重载(风暴没修掉,反而更糟);
clamp 到某个默认 ttl → 需要一个「默认 ttl 从哪来」的策略(`row_to_entry` 是纯 DB 读,拿不到 interval);
`get()` 直接返回 `Err` → 又会撞上 item 4(错误被 `.ok().flatten()` 吞掉),错误照样不可见。
**三条出路都需要先定契约**,且与 item 1 强耦合(两者都要求 live interval 参与 status 计算)。

---

### Item 3 — poisoned mutex 让调度线程 panic

**缺陷位置**:`crates/exam-engine/src/scheduler.rs:132`、`:197`、`:228`

```rust
self.cache.lock().expect("cache mutex poisoned")   // 132 / 197 / 228,共 3 处
```

只要持锁期间发生一次 panic,`Mutex` 就被 poison;之后**每一次** tick 都会在 `.expect()` 上 panic,
调度线程直接死掉,而不是把错误返回给调用方。

**测试**:`scheduler::tests::poisoned_cache_mutex_must_not_panic_the_scheduler`
(`crates/exam-engine/src/scheduler.rs:701`)

在**独立线程**里持锁故意 panic 一次(用 `handle.join().is_err()` 确认那次 panic 真的发生,
避免「mutex 没被毒化 → 断言空跑」),再用 `std::panic::catch_unwind` 包住
`Scheduler::due_indices(now)`,断言它**不得 panic**。

**捕获的失败输出**:

```
---- scheduler::tests::poisoned_cache_mutex_must_not_panic_the_scheduler stdout ----

thread '<unnamed>' (34257027) panicked at crates/exam-engine/src/scheduler.rs:708:13:
simulated panic while holding the cache lock

thread 'scheduler::tests::poisoned_cache_mutex_must_not_panic_the_scheduler' (34257026) panicked at crates/exam-engine/src/scheduler.rs:132:18:
cache mutex poisoned: PoisonError { .. }

thread 'scheduler::tests::poisoned_cache_mutex_must_not_panic_the_scheduler' (34257026) panicked at crates/exam-engine/src/scheduler.rs:722:9:
cache mutex 被 poison 后,scheduler 必须把错误返回给调用方,而不是 panic 掉调度线程(scheduler.rs:132 的 `.expect("cache mutex poisoned")` → 一次 panic 之后每个 tick 都 panic)
```

(中间那段 `scheduler.rs:132` 的 panic 正是缺陷本体 —— 不是测试自身的意外 panic。)

**为什么不是一行修复**:`due_indices(&self, now) -> Vec<usize>` 与 `tick(&mut self, ...) -> Vec<TickOutcome>`
都**没有错误返回通道**。要让「返回错误而不是 panic」成立,必须改 `Scheduler` 的公开 API
(`due_indices` 改 `Result<Vec<usize>, _>` / 或给 `ScheduleEntry` 加一个错误槽),
而 `due_indices` / `tick` 是 `lib.rs` 导出的公开 API(`pub use scheduler::{Scheduler, SchedulerConfig, TickOutcome}`),
调用方(`exam-cli` / `exam-app`)都要跟着改 → 跨 crate 的 API 变更,超出 T4a 边界。
(注:`PoisonError::into_inner()` 可以做到「不 panic 但继续用毒化的数据」,那是**另一种**语义,
不能替代「返回错误」—— 毒化的 cache 数据可能是不一致的。)

---

### Item 4 — DB 读错误被 `.ok().flatten()` 吞掉

**缺陷位置**:`crates/exam-engine/src/scheduler.rs:134`(`due_indices` 内)

```rust
let cached = self
    .cache
    .lock()
    .expect("cache mutex poisoned")   // 132
    .get(e.source.id())               // 133
    .ok()                              // 134 ← 读错误在这里被丢掉
    .flatten();                        // 135
```

`.ok()` 把 `Err` 变成 `None`,`.flatten()` 再把「没有这一行」(`None`)和「读失败」(`Some(None)`)
混成同一个 `None` —— **「读失败」与「没有缓存」不可区分**。后果:
`should_refresh(None, ..)` 恒为 `true` → cache 闸门彻底失效 → 每个 source 每个 tick 都重载;
退避侧虽然另有 `next_retry_at`(`scheduler.rs:124-128`)兜着,但 cache 侧的「失败即退避」永远不触发;
**最要命的是错误对调用方完全不可见** —— `TickOutcome.error` 永远是 `None`。

**测试**:`scheduler::tests::cache_read_error_is_surfaced_instead_of_being_swallowed`
(`crates/exam-engine/src/scheduler.rs:750`)

tick #1 成功(写入 Fresh 缓存)→ `break_schema_for_test()` 破坏 cache schema(让 `get` 返回 `Err`)
→ tick #2,断言这次 tick 的 outcome **必须带 error**。

**捕获的失败输出**:

```
---- scheduler::tests::cache_read_error_is_surfaced_instead_of_being_swallowed stdout ----

thread 'scheduler::tests::cache_read_error_is_surfaced_instead_of_being_swallowed' (34257025) panicked at crates/exam-engine/src/scheduler.rs:770:9:
cache DB 读失败必须被上报(TickOutcome.error),不能被 `.ok().flatten()` 静默吞掉。现状:错误消失 → cached=None → should_refresh 恒为 true → 每个 source 每个 tick 都重载,而且调用方完全看不到失败
```

**为什么不是一行修复**:同 item 3 —— `due_indices` 没有错误通道。要么给 `due_indices` 改返回类型
(`Result<Vec<usize>, EngineError>` 或 `Result<(Vec<usize>, Vec<EngineError>)>`),
要么让 `tick` 自己做 cache 读并把错误写进 `TickOutcome.error`(后者不动公开签名,但要重构 `tick` 的读缓存逻辑)。
两者都会牵动 `Scheduler` 的公开 API 与调用方 → 超出 T4a 边界。
另注:本项与 item 2 强耦合 —— 若 item 2 采取「负 TTL → `get()` 返回 `Err`」的修法,
**必须先修好本项的错误传播**,否则错误只是从「静默刷屏」变成「静默刷屏」。

---

### Item 5 — `EngineError::other(String)` 压平类型化错误

**缺陷位置**:`crates/exam-engine/src/error.rs:35`

```rust
/// 间隔调度 / 缓存 / 索引的更广义错误
#[error("engine error: {0}")]
Other(String),
```

`Other` 只存字符串。调用点(`index.rs:79` 等)习惯写成 `EngineError::other(e.to_string())`,
于是 **SQLite 错误的类型信息被彻底摧毁**:`downcast_ref::<rusqlite::Error>()` 永远返回 `None`;
`Error::source()` 也返回 `None`(该变体没有 `#[source]` 字段);错误只剩一句文本,无法按类型分支。
(`error.rs` 末尾的注释已经写明「不要手写 `impl From<EngineError> for anyhow::Error { anyhow!("{}", e) }`,
那种写法会 strip 掉 typed error」—— 但 `EngineError` 自己并没有提供「保留类型」的通道。)

**测试**:`error::tests::engine_error_other_keeps_typed_source_so_downcast_can_recover_it`
(`crates/exam-engine/src/error.rs:102`)

用 `thiserror` 定义一个假的类型化错误 `FakeSqliteError`(模拟 `rusqlite::Error`),
按 `index.rs:79` 的写法复现压平(`other(typed.to_string())`),然后断言:
(a) `err.source()` 必须是 `Some`;(b) `source().downcast_ref::<FakeSqliteError>()` 必须是 `Some`。

**捕获的失败输出**:

```
---- error::tests::engine_error_other_keeps_typed_source_so_downcast_can_recover_it stdout ----

thread 'error::tests::engine_error_other_keeps_typed_source_so_downcast_can_recover_it' (34257024) panicked at crates/exam-engine/src/error.rs:107:9:
EngineError::other() 必须把原始类型化错误保留为 `source`,否则 SQLite 错误类型被摧毁,`downcast_ref::<FakeSqliteError>()` 永远返回 None (现状:EngineError::Other(String) 没有任何 source)
```

**为什么不是一行修复**(任务书已点名这是设计变更):要让 `other()` 保留类型,`Other` 变体得从
`Other(String)` 改成 `Other(Box<dyn std::error::Error + Send + Sync>)`(或引入 `anyhow::Error` 作源错误类型,
`Cargo.toml:16` 已经声明了 `anyhow` 但 engine 的 `src/` 里没用)。这是**公开错误类型的形态变更**:
`EngineError` 是 `lib.rs` 导出的公开类型,所有 `EngineError::Other(...)` 构造点、
所有做 `match` 的地方都要跟着改,并且 `Box<dyn Error>` 不是 `PartialEq`/`Clone` —— 现有测试里
`EngineError::Other("simulated".into())` 这类写法(`scheduler.rs:449` `:545` `:596` `:650`)也要改。
**下一轮修复建议**:把 `Other(String)` 换成持 `Box<dyn Error + Send + Sync>` 的变体,
并保留一个 `other_msg(String)` 给纯文本场景;同时让 `index.rs` 等调用点直接传原始错误对象。

---

### Item 6 — LIKE 兜底 score 硬编码 `0.0`,排在负 bm25 之上

**缺陷位置**:`crates/exam-engine/src/search.rs:193`(`try_like`)、`crates/exam-engine/src/search.rs:276`(`try_like_card`)

```sql
SELECT id, src, question, answer, 0.0 FROM q
 WHERE nq LIKE ? ESCAPE '\' AND (? IS NULL OR src = ?)
 ORDER BY length(nq) LIMIT ?
```

LIKE 兜底的 score 被硬编码成 `0.0`,而 FTS5 的 `bm25()` 返回**负数**(越小越相关)。
两者根本不在同一尺度上,但 `SearchHit.score` / `CardHit.score` 是同一个 `f64` 字段,
调用方按 `score` 降序排时,**LIKE 兜底命中(0.0)会排在真实相关性命中(负数)之上**。

**测试**:`search::tests::like_fallback_score_never_outranks_fts_relevance_score`
(`crates/exam-engine/src/search.rs:737`)

必须**分别**调 `try_fts` 与 `try_like` —— 走 `search()` 钉不住:`search()`(`search.rs:108-114`)
先试 FTS,FTS 有命中就根本不会走 LIKE 分支,两个分数永远碰不到一起。
断言 `fts_hits[0].score > like_hits[0].score`。

**捕获的失败输出**:

```
---- search::tests::like_fallback_score_never_outranks_fts_relevance_score stdout ----

thread 'search::tests::like_fallback_score_never_outranks_fts_relevance_score' (34257028) panicked at crates/exam-engine/src/search.rs:745:9:
FTS 相关性命中必须严格高于 LIKE 兜底命中(fts=-2.1186702100458303 vs like=0)。今天 LIKE 兜底硬编码 0.0,而 bm25 是负值 → 按 score 降序排时 LIKE 命中排在真实相关性命中之上
```

**为什么不是一行修复**:不能简单地给 LIKE 兜底一个「足够小」的常数 —— `bm25()` 的取值下界随语料规模漂移
(实测本 fixture 上是 `-2.12`,大语料上会更负),**没有任何固定常数能保证排在所有 bm25 之下**。
正确修法是引入**分层排序**(例如 `SearchHit` 带上 tier,排序时先比 tier 再比 score,
或把 score 归一化到 `[0,1]` 区间),这会改 `SearchHit`/`CardHit` 的公开结构与排序语义
(`MatchKind` 已经存在但没参与排序)→ 属于结果排序契约的设计变更。
**下一轮修复建议**:给 `SearchHit`/`CardHit` 增加 `rank tier`(FTS 命中恒在 LIKE 兜底之上),
排序键改成 `(tier, score)`;`try_stem_exact` 返回的 `score: 1.0` + `match_kind: MatchKind::Like`
(R-016 P2-9 点名的 `MatchKind` 标错)也应在同一轮一起收敛。

---

## 3. 验证记录(全部实跑)

> 本机 `cargo` 被 `rtk` hook 改写,命令一律加 `command ` 前缀跑原生 cargo,
> 避免 R-016 §「环境问题」里记的「`rtk --ultra-compact` 静默返回 0」假绿灯。

### 3.1 六条 pinned 测试实跑确认为红

```
$ command cargo test --locked -p exam-engine --lib -- --ignored --test-threads=1

test result: FAILED. 0 passed; 6 failed; 0 ignored; 0 measured; 150 filtered out; finished in 0.01s
```

6 条全部 **assert 失败**,没有一条是编译错误 —— 失败输出见 §2 逐项「捕获的失败输出」。
`poisoned_cache_mutex_must_not_panic_the_scheduler` 的输出里额外出现
`scheduler.rs:132: cache mutex poisoned: PoisonError { .. }`,那正是缺陷本体的 panic 现场。

### 3.2 全 workspace 跑 `--ignored`

```
$ command cargo test --locked --workspace -- --ignored --test-threads=1
     Running unittests src/main.rs (target/debug/deps/exam_app-...)
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 23 filtered out; finished in 0.00s
     Running unittests src/main.rs (target/debug/deps/exam_cli-...)
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
     Running unittests src/lib.rs (target/debug/deps/exam_engine-...)
running 6 tests
test result: FAILED. 0 passed; 6 failed; 0 ignored; 0 measured; 150 filtered out; finished in 0.01s
```

`grep -rn '#\[ignore' crates/` 确认:整个 workspace **只有本次新增的 6 条** `#[ignore]`,
exam-app / exam-cli 原本一条都没有。

### 3.3 全量测试保持绿

```
$ command cargo test --locked --workspace
cargo test: 173 passed, 6 ignored (4 suites, 6.75s)
```

- 修复前基线:`173 passed`(0 ignored)
- 修复后:`173 passed` + `6 ignored` —— **通过数不变**(173),新增的 6 条全部走 `#[ignore]` 通道。
- 逐条 `#[ignore]` 理由(节选):
  `#[ignore = "R-016 P2-7 item 1: should_refresh 忽略 _interval 参数(cache.rs:96);见 docs/reports/R-021-engine-known-defects-pinned.md"]`

### 3.4 CI 门禁等价命令

```
$ command cargo fmt --all -- --check
FMT_CLEAN

$ command cargo clippy --locked -p exam-engine -p exam-cli --all-targets -- -D warnings
cargo clippy: No issues found
```

(`cargo fmt --all` 只重排了本次新增代码的一处换行;`git diff --stat` 确认 4 个文件 **+290 / -0**,纯增量。)

---

## 4. 未验证 / 遗留

1. ~~`cargo test --locked --workspace -- --ignored` 未跑全 workspace~~ — **已核实并补跑**:
   `grep -rn '#\[ignore' crates/` 显示**整个 workspace 只有本次新增的 6 条** `#[ignore]`;
   全 workspace 跑 `-- --ignored` 的结果是 exam-app `0 tests` / exam-cli `0 tests` / exam-engine `6 failed`。
   (顺带发现一条与本次无关的编译警告:`block v0.1.6` 会被未来的 Rust 版本拒绝 ——
   来自依赖树,不在本 ticket 范围内,未处理。)
2. **item 3 的断言粒度**:当前钉的是「poisoned mutex 不得让 scheduler panic」,
   而不是「必须返回某种特定错误」—— 因为 `Scheduler` 现在还没有错误返回通道,
   钉一个具体形状会提前替下一轮的设计做决定。下一轮定下 API 后,这条断言应升级为
   「返回 `Err` 且错误信息指明 cache mutex」。
3. **item 4 的断言粒度**:当前钉的是「错误必须出现在 `TickOutcome.error`」,
   没有钉「读失败时该不该重载」(fail-open vs fail-closed)—— 那同样是设计决策,留给下一轮。
4. **报告文件名**:`R-021` 由本 ticket 指定。若其它并行 implementer 也申请了 `R-021`,
   合并时需要人工改号。
5. **item 1 / item 2 的耦合**:这两条必须**一起修**。单修 item 1(把 `interval` 用起来)不会让
   item 2 的 `u64::MAX` 消失,因为 `compute_status` 仍在用存量 `ttl_secs`;
   单修 item 2 也解决不了 item 1,因为 `status == Expired` 的短路分支仍在 `should_refresh` 里抢先返回。

---

## 5. 复现命令

```bash
# 1) 确认六条 pinned 测试确为红
command cargo test --locked -p exam-engine --lib -- --ignored --test-threads=1

# 2) 确认全量仍然绿(173 passed / 6 ignored)
command cargo test --locked --workspace

# 3) CI 门禁等价
command cargo fmt --all -- --check
command cargo clippy --locked -p exam-engine -p exam-cli --all-targets -- -D warnings
```
