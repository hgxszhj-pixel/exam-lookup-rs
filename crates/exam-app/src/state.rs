//! 全局状态:DB 连接 / 设置 / 主题 / 错题本。

use crate::wrongbook::WrongBookStore;
use exam_engine::watcher::DataRootWatcher;
use exam_engine::{
    BuildStats, CardHit, EngineError, IndexBuilder, MatchKind, SearchHit, SearchQuery,
};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread::JoinHandle;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Theme {
    Light,
    Dark,
    #[default]
    System,
}

impl Theme {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
            Self::System => "system",
        }
    }

    /// 解析 Theme 到 `data-theme` 实际取值(`System` → 跟随 prefers-color-scheme,
    /// 渲染时由 CSS `@media (prefers-color-scheme: dark)` 兜底,attr 留空即可)。
    pub fn data_attr(self) -> Option<&'static str> {
        match self {
            Self::Light => Some("light"),
            Self::Dark => Some("dark"),
            Self::System => None,
        }
    }
}

/// 把当前 Theme 写入 `document.documentElement[data-theme]`。
/// Desktop 启动时 + Settings 保存后各调一次。
pub fn apply_theme_to_root(theme: Theme) {
    let script = match theme.data_attr() {
        Some(v) => format!(r#"document.documentElement.setAttribute('data-theme','{v}');"#),
        None => r#"document.documentElement.removeAttribute('data-theme');"#.to_string(),
    };
    let _ = dioxus::document::eval(&script);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppSettings {
    pub theme: Theme,
    pub data_root: PathBuf,
    pub db_path: PathBuf,
    /// 错题本文件在哪;`None` = 用应用数据目录下的默认位置
    /// (`dirs::data_dir()`,**不可重定向**)。
    ///
    /// 这个字段存在的理由:**测试必须能指向临时目录**。
    /// 旧实现里 `bootstrap_from` 无条件走默认路径 ⇒ 每个 app 测试都会去
    /// **读**用户的真实 `wrong.json`;而文件损坏时 `WrongBookStore::load_from`
    /// 会把损坏的原始文件 **rename 成 `.corrupt` 备份** ⇒
    /// 在真实文件恰好损坏的机器上,`cargo test` 会动用户的文件。
    /// (和 `data_root` / `db_path` 同一类:都是「东西放哪」。)
    pub wrong_book_path: Option<PathBuf>,
    /// data_root 文件变化时是否自动 rebuild_index(Phase M)
    pub auto_rebuild: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            data_root: default_data_root(),
            db_path: default_db_path(),
            wrong_book_path: None,
            auto_rebuild: false,
        }
    }
}

impl AppSettings {
    pub fn theme_from_str(s: &str) -> Theme {
        match s {
            "light" => Theme::Light,
            "dark" => Theme::Dark,
            _ => Theme::System,
        }
    }
}

/// 环境变量名:覆盖默认 `data_root`(题库 JSON 所在目录)。
///
/// 用途:部署/开发时把题库目录指到别处 —— 不必改代码,更不必写死某个人的家目录。
pub const ENV_DATA_ROOT: &str = "EXAM_LOOKUP_DATA_ROOT";

/// 应用数据目录(macOS:`~/Library/Application Support/exam-lookup-rs`)。
///
/// 与 `wrongbook.rs::wrong_book_path` 同源 —— 错题本、设置、索引库都放这儿。
fn app_data_dir() -> PathBuf {
    dirs::data_dir()
        .map(|d| d.join("exam-lookup-rs"))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// 默认索引库路径 —— 落在**应用数据目录**里。
///
/// 旧实现是相对路径 `"questions.db"`:从 macOS `.app` bundle 启动时 CWD=`/`
/// → 相对路径解析成 `/questions.db` → 建库/写入失败。相对路径依赖 CWD 就是 bug。
fn default_db_path() -> PathBuf {
    app_data_dir().join("questions.db")
}

/// 默认 `data_root`(题库 JSON 所在目录)。
///
/// - `EXAM_LOOKUP_DATA_ROOT` 环境变量优先(可覆盖);
/// - 否则 `~/exam-lookup`。
///
/// 旧实现硬编码 `/Users/hgxszhj/x_videos-dowloads/exam-lookup` —— 换台机器就指空。
fn default_data_root() -> PathBuf {
    default_data_root_from(std::env::var_os(ENV_DATA_ROOT))
}

/// `default_data_root` 的纯函数版本 —— 环境变量给值就用它,否则用**当前用户**家目录。
///
/// 拆出来是为了能在测试里直接验证覆盖逻辑,而不去改进程级环境变量。
///
/// **为什么是 `<home>/x_videos-dowloads/exam-lookup`**:这是被移植的 Python 项目
/// (`exam-lookup`)在本机的真实位置。上一版推导成了 `<home>/exam-lookup` ——
/// 一个**哪儿都不存在**的路径:于是 app 打开一个不存在的题库目录、建了个空的索引文件,
/// 最后报的是一句原始 SQL 错误 `no such table: q`(2026-11-21 由用户截图发现)。
/// 推导必须落在**真实存在**的位置;这台机器上放不下时用 `EXAM_LOOKUP_DATA_ROOT` 覆盖。
fn default_data_root_from(env: Option<std::ffi::OsString>) -> PathBuf {
    if let Some(v) = env {
        if !v.is_empty() {
            return PathBuf::from(v);
        }
    }
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("x_videos-dowloads")
        .join("exam-lookup")
}

fn default_settings_path() -> PathBuf {
    if let Some(dir) = dirs::config_dir() {
        dir.join("exam-lookup-rs").join("settings.json")
    } else {
        PathBuf::from("exam-lookup-rs.settings.json")
    }
}

/// DB 状态。
///
/// **没有 `Loading` 变体** —— `ui/{ask,shell,settings}.rs` 对本枚举做**穷尽匹配**
/// (无 `_` 兜底臂),加变体 = 那三个文件编译不过,而它们不归本文件所有。
/// 「加载中」曾用独立的 `AppState::loading` 标志表达(见 R-025 报告),但该标志
/// **只写不读**(没有任何 UI 读它),已在 R-035 报告中作为死代码删除 ——
/// 目前 `DbStatus` **没有**任何「加载中」状态表达。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum DbStatus {
    #[default]
    Unloaded,
    Ready {
        questions: usize,
    },
    Error(String),
}

/// watcher 消费线程的**代际**句柄(P1-3 / H4)。
///
/// 代际独立:每一代线程拥有**自己的**停止标志 `Arc<AtomicBool>`。
///
/// 修复前的 bug(H4):所有代共用 `watcher_enabled` 一个 `AtomicBool`。
/// `stop_watcher` 把它置 `false` 后,紧接着的 `ensure_watcher` 又置回 `true` ——
/// 旧代线程的 `while enabled.load()` 再次为真 → **旧代复活**,
/// 继续用**旧的 data_root** 重建索引,把新一代的结果覆盖掉。
///
/// 现在:停旧代只置**旧代自己**的标志;旧代一定退出由 `stop_watcher` 的 join 保证。
pub struct WatcherSlot {
    /// 本代专属的**停止请求**标志。
    ///
    /// 语义:`true` = 已请求停止 → 该代线程退出消费循环;初始 `false` = 运行中。
    ///
    /// 标志名与语义**对齐**(旧实现叫 `stop` 却是 `true` = 运行中,容易写反:
    /// 按名字写 `stop.store(false)` 反而会把线程复活)。
    stop: Arc<AtomicBool>,
    /// 线程句柄。`stop_watcher` **真正 join**(不是 detach):
    /// 保证"旧代完全退出"之后调用方才可能启新一代。
    join: JoinHandle<()>,
}

/// watcher 消费线程的 poll 周期。
///
/// 同时也是 `stop_watcher` 的 join 延迟上界(线程最迟一个周期后看到停止标志)。
/// 500ms → 100ms:停止延迟从半秒降到百毫秒级,文件事件检测延迟同样可接受。
const WATCHER_POLL_INTERVAL: Duration = Duration::from_millis(100);

/// 全局应用状态 — 通过 `provide_context` 注入子树。
///
/// `db` 用 `Arc<Mutex<Option<Connection>>>` 包装:
/// - `Connection` 是 `Send` 但非 `Sync`(rusqlite 保守做法)
/// - `Mutex<Option<Connection>>` 是 `Send + Sync`
/// - `Arc<...>` 提供 Clone
///   这样既满足 `use_context_provider(T: Clone)`,又能在多组件共享。
#[derive(Clone)]
pub struct AppState {
    pub settings: Arc<RwLock<AppSettings>>,
    pub db: Arc<Mutex<Option<Connection>>>,
    pub wrong_book: WrongBookStore,
    pub db_status: Arc<RwLock<DbStatus>>,
    /// Phase M:防并发 rebuild — 用户点按钮 + watcher 线程 + bootstrap 同时只一个跑。
    pub rebuild_lock: Arc<Mutex<()>>,
    /// watcher 消费线程的**当前代**(`None` = 未启动)。见 [`WatcherSlot`]:停止是**代际独立**的。
    pub watcher: Arc<Mutex<Option<WatcherSlot>>>,
    /// UI 指示:当前是否有 watcher 在跑。
    ///
    /// **不是**线程的停止标志 —— 停止标志是每代私有的(见 [`WatcherSlot::stop`]);
    /// 共享标志会让"停旧代 + 启新代"复活旧代(H4)。
    pub watcher_enabled: Arc<AtomicBool>,
}

impl AppState {
    /// 创建并尝试加载 DB(失败不 panic,只置状态)。
    ///
    /// 设置文件三态处理(见 [`SettingsLoad`]):
    /// - `Loaded` → 用文件里的配置;
    /// - `Missing` → 用默认值(**合法**:还没有配置文件);
    /// - `Corrupt` → **报错**并用默认值启动,但 [`save_settings`] 会拒绝覆盖那个损坏文件
    ///   ⇒ 用户的原文件不会被"默认值"悄悄顶掉(L2)。
    pub fn bootstrap() -> Self {
        match load_settings() {
            SettingsLoad::Loaded(s) => Self::bootstrap_from(s),
            SettingsLoad::Missing => Self::bootstrap_from(AppSettings::default()),
            SettingsLoad::Corrupt { path, reason } => {
                tracing::error!(
                    path = %path.display(),
                    reason = %reason,
                    "设置文件损坏:已用默认值启动;保存将被拒绝以保护原文件"
                );
                Self::bootstrap_from(AppSettings::default())
            }
        }
    }

    /// Phase M:从指定 settings 引导 — 公开以便测试,且若 `auto_rebuild=true` 启 watcher。
    ///
    /// `ensure_watcher` 失败(目录消失 / IO 错)→ 仅 `tracing::warn!`,**不** panic — UI 可正常启动。
    pub fn bootstrap_from(settings: AppSettings) -> Self {
        let auto_rebuild_enabled = settings.auto_rebuild;
        let data_root = settings.data_root.clone();
        // 错题本路径:settings 指定了就用它(测试指临时目录),否则用应用数据目录下的默认位置。
        let wrong_book = match &settings.wrong_book_path {
            Some(p) => WrongBookStore::load_from(p.clone()),
            None => WrongBookStore::load_or_default(),
        };
        let db_path = settings.db_path.clone();
        let db: Arc<Mutex<Option<Connection>>> = Arc::new(Mutex::new(None));
        // 父目录可能还不存在(首次运行 + 默认路径在应用数据目录里)→ 先建出来。
        // 建不出来**不静默**:紧接着的 DB open 会失败,那条路径已经会写 DbStatus::Error;
        // 这里再报一次,免得"建目录失败"这件事本身被吞掉。
        if let Some(parent) = db_path.parent() {
            if !parent.as_os_str().is_empty() {
                if let Err(e) = std::fs::create_dir_all(parent) {
                    tracing::warn!(
                        path = %parent.display(),
                        error = %e,
                        "创建 DB 父目录失败(后续打开 DB 也会失败)"
                    );
                }
            }
        }
        let status = match Connection::open(&db_path) {
            Ok(c) => {
                let s = if index_table_exists(&c) {
                    match count_questions(&c) {
                        Ok(n) => DbStatus::Ready {
                            questions: n as usize,
                        },
                        Err(e) => DbStatus::Error(format!("读取 DB 失败:{e}")),
                    }
                } else {
                    // **没有题库表 = 索引还没建**(首次运行,或 DB 文件被清空/换过)。
                    //
                    // 旧实现直接去 `SELECT count(*) FROM q`,拿到的是一句原始 SQL 错误
                    // 「no such table: q」—— 用户完全看不出该做什么(2026-11-21 截图)。
                    // 这里改成**可执行**的提示:去 Settings 点『重建索引』;顺带把
                    // 「题库目录不存在」也说清楚(那才是根因)。
                    let mut msg = format!("索引尚未建立({} 里还没有题库表)", db_path.display());
                    if !data_root.exists() {
                        msg.push_str(&format!(";题库目录也不存在:{}", data_root.display()));
                    }
                    msg.push_str(" —— 请在 Settings 里点『重建索引』");
                    DbStatus::Error(msg)
                };
                if let Ok(mut g) = db.lock() {
                    *g = Some(c);
                }
                s
            }
            Err(e) => DbStatus::Error(format!("打开 DB 失败:{} ({e})", db_path.display())),
        };
        let rebuild_lock = Arc::new(Mutex::new(()));
        let watcher: Arc<Mutex<Option<WatcherSlot>>> = Arc::new(Mutex::new(None));
        let watcher_enabled = Arc::new(AtomicBool::new(false));
        let state = Self {
            settings: Arc::new(RwLock::new(settings)),
            db,
            wrong_book,
            db_status: Arc::new(RwLock::new(status)),
            rebuild_lock,
            watcher,
            watcher_enabled,
        };
        // Phase M:若用户上次会话开了 auto_rebuild,启动时直接启 watcher
        if auto_rebuild_enabled {
            if let Err(e) = state.ensure_watcher() {
                tracing::warn!(
                    data_root = %data_root.display(),
                    error = %e,
                    "bootstrap 启 watcher 失败,UI 可手动重试"
                );
            }
        }
        state
    }

    pub fn search(
        &self,
        query: &str,
        bank: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SearchHit>, String> {
        let guard = self.db.lock().map_err(|e| e.to_string())?;
        let conn = guard.as_ref().ok_or_else(|| "DB 未就绪".to_string())?;
        let mut q = SearchQuery::new(query).with_limit(limit);
        if let Some(b) = bank {
            q = q.with_bank(b);
        }
        exam_engine::search::search(conn, &q).map_err(|e| match e {
            EngineError::Other(s) => s,
            other => format!("{other:?}"),
        })
    }

    /// 卡片搜索(Phase G):查 `card` / `card_fts`。
    pub fn search_cards(&self, query: &str, limit: usize) -> Result<Vec<CardHit>, String> {
        let guard = self.db.lock().map_err(|e| e.to_string())?;
        let conn = guard.as_ref().ok_or_else(|| "DB 未就绪".to_string())?;
        let q = SearchQuery::new(query).with_limit(limit);
        exam_engine::search::search_cards(conn, &q).map_err(|e| match e {
            EngineError::Other(s) => s,
            other => format!("{other:?}"),
        })
    }

    /// 不可变访问 Connection(&Connection)。失败 → String。
    pub fn conn(&self) -> Result<std::sync::MutexGuard<'_, Option<Connection>>, String> {
        self.db.lock().map_err(|e| e.to_string())
    }

    /// DB 状态快照(`ui/{ask,shell,settings}.rs` 在用)。
    pub fn db_status_snapshot(&self) -> DbStatus {
        self.db_status
            .read()
            .map(|s| s.clone())
            .unwrap_or(DbStatus::Unloaded)
    }

    /// **浏览模式**:取前 N 张卡片 —— 要的是「有什么」,不是「匹配什么」。
    ///
    /// 直接查 `card` 表,**不走 FTS**:浏览时根本没有查询词。
    ///
    /// 卡片页此前是**空白**的 —— 卡片只在用户输入关键词后才出现
    /// (用户反馈:「界面怎么没有题目」)。现在默认列出前 N 张,搜索框变成**筛选**。
    ///
    /// SQL 放在这儿而不是 UI 层:本仓的边界是「UI 通过 `AppState` 碰 DB」。
    pub fn browse_cards(&self, limit: usize) -> Result<Vec<CardHit>, String> {
        let guard = self.db.lock().map_err(|e| e.to_string())?;
        let Some(conn) = guard.as_ref() else {
            return Ok(Vec::new());
        };
        let mut stmt = conn
            .prepare("SELECT id, src, title, body, source_note FROM card ORDER BY src, id LIMIT ?1")
            .map_err(|e| format!("prepare 失败:{e}"))?;
        let rows = stmt
            .query_map(rusqlite::params![limit as i64], |r| {
                Ok(CardHit {
                    id: r.get(0)?,
                    src: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    title: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    body: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                    source_note: r.get(4)?,
                    score: 0.0,
                    // 浏览模式没有「匹配方式」;UI 上那一栏只在**搜索**时才显示。
                    match_kind: MatchKind::Like,
                })
            })
            .map_err(|e| format!("查询失败:{e}"))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| format!("读行失败:{e}"))?);
        }
        Ok(out)
    }

    /// 从 `data_root`(bank JSON + crawl 目录)重建索引到 `db_path`。
    ///
    /// **错误是类型化的**(`RebuildError`):控制流(跳过 vs 失败)只允许依赖
    /// [`RebuildError`] 的**变体**;文案只用于日志/展示。旧实现返回裸 `String`,
    /// watcher 靠 `Err(e) if e == "已有重建正在进行"` 判别 ——
    /// 改一次文案就静默改一次控制流(L8)。
    ///
    /// Phase H:SettingsPage "Rebuild now" 按钮 + 真实数据 E2E 入口。
    ///
    /// Phase M:用 `rebuild_lock.try_lock()` 防并发 — 用户点按钮 + watcher 线程 + bootstrap
    /// 同时只一个能跑。锁不上立即返 Err,UI 显示"重建中…"(而不是阻塞 UI 线程)。
    /// `Err(e) if e == "已有重建在进行"` 判别 —— 改一次文案就静默改一次控制流(L8)。
    pub fn rebuild_index(
        &self,
        data_root: &Path,
        db_path: &Path,
    ) -> Result<BuildStats, RebuildError> {
        let _guard = self
            .rebuild_lock
            .try_lock()
            .map_err(|_| RebuildError::RebuildInProgress)?;
        let out = self.rebuild_and_swap(data_root, db_path);
        if let Err(e) = &out {
            if let Ok(mut s) = self.db_status.write() {
                *s = DbStatus::Error(e.to_string());
            }
        }
        out
    }

    /// 一次性 build 到指定 db_path(独立连接),再原子替换 `self.db` 里的 Connection。
    fn rebuild_and_swap(
        &self,
        data_root: &Path,
        db_path: &Path,
    ) -> Result<BuildStats, RebuildError> {
        // 1. 一次性 build 到指定 db_path(独立连接,不影响 self.db)
        let mut builder =
            IndexBuilder::open(db_path).map_err(|source| RebuildError::OpenIndexFailed {
                path: db_path.to_path_buf(),
                source,
            })?;
        let stats = builder
            .rebuild(data_root)
            .map_err(|e| RebuildError::RebuildFailed {
                data_root: data_root.to_path_buf(),
                source: e,
            })?;

        // 2. 打开新的 readonly 连接 + 写回 self.db
        let new_conn = Connection::open_with_flags(
            db_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
        )
        .map_err(|source| RebuildError::OpenReadonlyFailed {
            path: db_path.to_path_buf(),
            source,
        })?;

        {
            let mut guard = self
                .db
                .lock()
                .map_err(|e| RebuildError::LockPoisoned(e.to_string()))?;
            *guard = Some(new_conn);
        }

        // 3. 写 db_status = Ready{N}
        if let Ok(mut s) = self.db_status.write() {
            *s = DbStatus::Ready {
                questions: stats.questions,
            };
        }
        Ok(stats)
    }

    // ── Phase M:DataRootWatcher 接入 ──────────────────────────────────

    /// 幂等启动 watcher 消费线程(若已存在则 no-op)。
    ///
    /// 流程:
    /// 1. 检查 `self.watcher` slot,已 Some → 早返
    /// 2. 读当前 settings.data_root,调 `engine::watcher::watch()` 创 OS watcher
    /// 3. spawn std::thread 消费 `rx.recv_timeout(WATCHER_POLL_INTERVAL)` 循环,每次事件触发 `rebuild_index`
    /// 4. 存 [`WatcherSlot`]{stop 标志 + 线程句柄} 进 slot
    ///
    /// 失败(目录消失 / data_root 不存在)→ 返 Err,**不** panic。
    pub fn ensure_watcher(&self) -> Result<(), String> {
        // 1. 幂等检查 —— 全程持锁直到 slot 填好。
        //    旧实现"检查后释放锁、再 spawn、再加锁写 slot"存在 double-spawn 竞态:
        //    并发调用时后到的会顶掉先到的 handle,被顶掉的线程既没人 join 也没人能停
        //    → 变成永久孤儿线程(它的停止标志永远不会被置 false)。
        let mut slot = self.watcher.lock().map_err(|e| e.to_string())?;
        if slot.is_some() {
            return Ok(());
        }

        // 2. 读当前 data_root (snapshot 一次,启动期固定;Step 3 会接 settings 变化重启)
        let (data_root, db_path) = {
            let s = self.settings.read().map_err(|e| e.to_string())?;
            (s.data_root.clone(), s.db_path.clone())
        };

        // 3. 启 OS watcher(失败:目录消失 / IO 错)
        let watcher = exam_engine::watcher::watch(&data_root, Duration::from_millis(300))
            .map_err(|e| format!("启动 data_root 监听失败 ({}): {e}", data_root.display()))?;

        // 4. 启消费线程 —— 停止标志**每代独有**(H4):
        //    停旧代只置旧代自己的标志,启新代不会把旧代"复活"。
        //    语义:`false` = 运行中;`stop_watcher` 置 `true` = 请求停止。
        let stop = Arc::new(AtomicBool::new(false));
        let stop_in_thread = Arc::clone(&stop);
        let state_clone = self.clone();
        let join = std::thread::Builder::new()
            .name("data-root-watcher".into())
            .spawn(move || {
                watcher_consumer_loop(state_clone, watcher, stop_in_thread, data_root, db_path)
            })
            .map_err(|e| format!("spawn watcher 线程失败: {e}"))?;

        *slot = Some(WatcherSlot { stop, join });
        self.watcher_enabled.store(true, Ordering::Relaxed);
        Ok(())
    }

    /// 停止 watcher 消费线程:置**本代**停止标志为 false,并**真正 join** 线程。
    ///
    /// 修复前(P1-3):只是把 handle 从 slot take 掉 → 线程 detach 继续跑,
    /// 且共享的 `watcher_enabled` 会被下一代重新置 true → 旧代复活,
    /// 用旧 data_root 重建索引覆盖新索引。
    ///
    /// 现在:join 保证"旧代完全退出"之后调用方才可能启下一代。
    /// 注意 join 最多阻塞一个 poll 周期(见 [`WATCHER_POLL_INTERVAL`]),
    /// 或等当前正在跑的重建结束 —— 因此 UI 侧应在**后台线程**调用本方法。
    pub fn stop_watcher(&self) {
        // UI 状态立即置 false(不等 join,免得 UI 以为还在跑)
        self.watcher_enabled.store(false, Ordering::Relaxed);

        // take 出 slot —— **先释放锁再 join**:持锁等线程会挡住 ensure_watcher
        let taken = match self.watcher.lock() {
            Ok(mut slot) => slot.take(),
            Err(e) => {
                tracing::warn!(error = %e, "stop_watcher: 取 watcher slot 失败");
                None
            }
        };
        let Some(slot) = taken else { return };

        // 只停**这一代**:置本代专属标志 → 新一代的标志不受影响,旧代也回不来
        slot.stop.store(true, Ordering::Relaxed);

        // 真正 join(旧实现是 detach —— 旧线程继续跑)
        if slot.join.join().is_err() {
            tracing::warn!("watcher 消费线程 panic(已 join)");
        }
    }

    /// 当前是否启用了 watcher 消费循环(用于 UI 反映状态)。
    #[allow(dead_code)] // 目前只有 state.rs 自己的测试在用;ui/ 未接入
    pub fn is_watcher_enabled(&self) -> bool {
        self.watcher_enabled.load(Ordering::Relaxed)
    }

    /// Phase M+:把 watcher 状态对齐到 `enabled` flag + 当前 settings。
    ///
    /// 在 SettingsPage "保存" 按钮 / 路径变更时调用,确保 watcher 监听新路径:
    /// - `enabled=true` → `stop_watcher` + `ensure_watcher`(**总是** 强制重启,因路径可能已变)
    /// - `enabled=false` → `stop_watcher`
    ///
    /// 失败仅 `tracing::warn!`,UI 仍可正常用。
    ///
    /// 注意:`stop_watcher` 会 join 旧线程 → 本方法**可能阻塞**(最多一个 poll 周期,
    /// 或当前正在跑的重建的剩余时间)。UI 侧应在后台线程调用(见 `ui/settings.rs`)。
    pub fn sync_watcher(&self, enabled: bool) {
        if enabled {
            self.stop_watcher();
            if let Err(e) = self.ensure_watcher() {
                tracing::warn!(error = %e, "sync_watcher: 启 watcher 失败");
            }
        } else {
            self.stop_watcher();
        }
    }
}

/// 重建相关错误 —— **类型化**(L8)。
///
/// 控制流(跳过 vs 失败)只允许依赖**变体**;文案只用于日志/展示。
///
/// 旧实现返回裸 `String`,watcher 靠 `Err(e) if e == "已有重建在进行"` 判别 ——
/// 改一次文案就静默改一次控制流(要么把"跳过"变成"失败",要么反过来)。
#[derive(Debug, thiserror::Error)]
pub enum RebuildError {
    /// 已有重建正在进行(并发保护触发)。
    ///
    /// **单位变体**:不带文案 —— 没有可改的字面量,也就没有文案漂移。
    #[error("已有重建正在进行")]
    RebuildInProgress,
    /// 打开索引文件失败。
    ///
    /// source 是 `EngineError`(`IndexBuilder::open` 的错误类型),不是
    /// `rusqlite::Error` —— 后者是**直接**用 `Connection::open` 那条路径的错误。
    #[error("打开索引文件失败:{path}")]
    OpenIndexFailed {
        path: PathBuf,
        #[source]
        source: EngineError,
    },
    /// 重建索引失败。
    #[error("重建索引失败(data_root={data_root}):{source}")]
    RebuildFailed {
        data_root: PathBuf,
        #[source]
        source: EngineError,
    },
    /// 重建后打开只读连接失败。
    #[error("打开只读连接失败:{path}")]
    OpenReadonlyFailed {
        path: PathBuf,
        #[source]
        source: rusqlite::Error,
    },
    /// 内部锁中毒。
    ///
    /// **这个变体带不了 `#[source]`**:`PoisonError<T>` 的载荷是那个被污染的
    /// `MutexGuard<Option<Connection>>` —— 它不是 `Send`,带不进要跨线程传播的
    /// 错误类型;而且把整条 DB 连接锁在错误里也不是好主意。只留可读描述。
    #[error("内部锁中毒:{0}")]
    LockPoisoned(String),
}

/// watcher 侧对一次重建结果的处置 —— **纯函数**,便于测试。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RebuildOutcome {
    /// 重建成功(统计摘要)。
    Rebuilt {
        banks: usize,
        questions: usize,
        cards: usize,
        errors: usize,
    },
    /// 已有重建正在进行 → **跳过**(不算失败;下次事件会再试)。
    Skipped,
    /// 重建失败(文案仅用于日志,**不参与**控制流)。
    Failed(String),
}

/// 把一次重建结果分类 —— **只依赖错误变体,不依赖文案**(L8)。
///
/// 这是 watcher 的**唯一**决策点:生产端(`rebuild_index`)只产类型化错误,
/// 消费端(这里)只匹配变体 ⇒ 两端不可能因为"改了个文案"而错位。
pub fn classify_rebuild_result(r: Result<BuildStats, RebuildError>) -> RebuildOutcome {
    match r {
        Ok(stats) => RebuildOutcome::Rebuilt {
            banks: stats.banks,
            questions: stats.questions,
            cards: stats.cards,
            errors: stats.errors,
        },
        Err(RebuildError::RebuildInProgress) => RebuildOutcome::Skipped,
        Err(e) => RebuildOutcome::Failed(e.to_string()),
    }
}

/// Phase M:watcher 消费线程函数 — `rx.recv_timeout(WATCHER_POLL_INTERVAL)` 循环,事件触发重建。
///
/// 参数:
/// - `state`:AppState clone(Arc 字段共享锁)
/// - `watcher`:DataRootWatcher 持有 OS watcher + 接收端
/// - `stop`:**本代专属**停止标志(H4 —— 共享标志会让旧代被新一代复活);
///   语义 `true` = 已请求停止
/// - `data_root` / `db_path`:snapshot 启动时的路径(Step 3 接 settings 变化重启时再 snapshot)
fn watcher_consumer_loop(
    state: AppState,
    watcher: DataRootWatcher,
    stop: Arc<AtomicBool>,
    data_root: PathBuf,
    db_path: PathBuf,
) {
    use std::sync::mpsc::RecvTimeoutError;
    tracing::info!(data_root = %data_root.display(), "watcher 消费线程启动");
    while !stop.load(Ordering::Relaxed) {
        match watcher.rx.recv_timeout(WATCHER_POLL_INTERVAL) {
            Ok(_event) => {
                // 重建 — 用 try_lock;锁不上(用户正在手动重建)skip,下次事件会再试。
                // 决策只看**错误变体**(见 [`classify_rebuild_result`])。
                match classify_rebuild_result(state.rebuild_index(&data_root, &db_path)) {
                    RebuildOutcome::Rebuilt {
                        banks,
                        questions,
                        cards,
                        errors,
                    } => {
                        tracing::info!(banks, questions, cards, errors, "watcher 触发自动重建完成")
                    }
                    RebuildOutcome::Skipped => {
                        tracing::debug!("watcher 跳过: 已有重建正在进行");
                    }
                    RebuildOutcome::Failed(msg) => {
                        tracing::warn!(error = %msg, "watcher 触发自动重建失败");
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => {
                tracing::info!("watcher 通道断开,消费线程退出");
                break;
            }
        }
    }
    tracing::info!("watcher 停止标志置位,消费线程退出");
    // watcher 在此 Drop → OS watcher 停 → 监听结束
}

fn count_questions(c: &Connection) -> rusqlite::Result<i64> {
    c.query_row("SELECT count(*) FROM q", [], |r| r.get(0))
}

/// 索引里有没有题库表 `q`。
///
/// 有表 = 索引建过;没表 = 这个 DB 文件是空的 / 没建过索引。
/// 用它把「索引尚未建立」与「读 DB 出错」区分开 —— 前者要用户去重建,后者是真出错。
fn index_table_exists(c: &Connection) -> bool {
    c.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='q'",
        [],
        |r| r.get::<_, i64>(0),
    )
    .map(|n| n > 0)
    .unwrap_or(false)
}

/// 设置文件加载结果 —— **三态**(L2)。
///
/// 「还没有配置文件」与「配置文件坏了」必须可区分:
/// 前者回落默认值是**合法**的;后者回落默认值 = 下一次保存会把用户的原文件覆盖掉。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsLoad {
    /// 还没有配置文件 → 用默认值合法。
    Missing,
    /// 成功读到并解析。
    Loaded(AppSettings),
    /// 文件在,但读不了 / 解析不了 → **不得**用默认值覆盖它。
    Corrupt {
        /// 出问题的文件路径。
        path: PathBuf,
        /// 人类可读的原因。
        reason: String,
    },
}

/// 读设置文件(默认路径)。
pub fn load_settings() -> SettingsLoad {
    load_settings_at(&default_settings_path())
}

/// 读指定路径的设置文件 —— **路径可注入** ⇒ 真实 round-trip 可测。
fn load_settings_at(path: &Path) -> SettingsLoad {
    let raw = match std::fs::read_to_string(path) {
        Ok(s) => s,
        // 没有这个文件 = 合法状态(首次运行),不是错误。
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return SettingsLoad::Missing,
        Err(e) => {
            return SettingsLoad::Corrupt {
                path: path.to_path_buf(),
                reason: format!("读取失败:{e}"),
            }
        }
    };
    match serde_json::from_str::<RawSettings>(&raw) {
        Ok(parsed) => SettingsLoad::Loaded(AppSettings {
            theme: AppSettings::theme_from_str(&parsed.theme),
            data_root: PathBuf::from(parsed.data_root),
            db_path: PathBuf::from(parsed.db_path),
            // 缺失视为 false(老 settings.json 无此字段)— 兼容向前
            auto_rebuild: parsed.auto_rebuild,
            // 错题本路径**不落盘**(settings.json 里没有这一项)——
            // 它是每次启动的覆盖,默认走应用数据目录;测试用它指向临时目录。
            wrong_book_path: None,
        }),
        Err(e) => SettingsLoad::Corrupt {
            path: path.to_path_buf(),
            reason: format!("解析失败:{e}"),
        },
    }
}

/// 保存设置到默认路径(UI 调用)。
pub fn save_settings(s: &AppSettings) -> Result<(), String> {
    save_settings_at(&default_settings_path(), s)
}

/// 保存设置到指定路径 —— **路径可注入** ⇒ 真实 round-trip 可测。
///
/// **保护用户文件**:磁盘上已经存在、但**损坏**的 settings.json → **拒绝覆盖**。
///
/// 否则:加载失败 → 静默回落默认值 → 用户点一次"保存" → 用户的真实配置
/// (哪怕已经损坏、还可能手工救回)被默认值顶掉 —— 不可逆的数据丢失。
/// 拒绝写入并把原因报给 UI,让用户自己去修/删那个文件。
fn save_settings_at(path: &Path, s: &AppSettings) -> Result<(), String> {
    if let SettingsLoad::Corrupt { path: bad, reason } = load_settings_at(path) {
        return Err(format!(
            "设置文件损坏,已拒绝覆盖({}):{reason}。请手动修复或删除该文件后重试。",
            bad.display()
        ));
    }
    let raw = RawSettings {
        theme: s.theme.as_str().to_string(),
        data_root: s.data_root.to_string_lossy().to_string(),
        db_path: s.db_path.to_string_lossy().to_string(),
        auto_rebuild: s.auto_rebuild,
    };
    let json = serde_json::to_string_pretty(&raw).map_err(|e| e.to_string())?;
    crate::atomic_write::write_atomic(path, json.as_bytes())
        .map_err(|e| format!("写入设置失败:{} ({e})", path.display()))
}

/// 原子写:先写同目录临时文件,再 rename 覆盖。
///
/// 避免"写到一半崩了 → settings.json 截断 → 既读不出来、又被 `save_settings_at`
/// 拒绝 → 用户再也存不了设置"的死锁。

#[derive(Serialize, Deserialize)]
struct RawSettings {
    theme: String,
    data_root: String,
    db_path: String,
    /// `serde(default)` 兼容老 settings.json 缺此字段(Phase M 之前的版本)
    #[serde(default)]
    auto_rebuild: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wrongbook::WrongBook;

    /// 造一个**不碰用户真实数据**的 AppState(临时目录 + 临时 db)。
    ///
    /// `AppState::bootstrap()` 会去读真实的 settings.json、打开真实的 db 路径 ——
    /// 测试不该碰用户数据,所以统一走这个 helper。
    fn test_state(dir: &tempfile::TempDir) -> AppState {
        AppState::bootstrap_from(AppSettings {
            data_root: dir.path().to_path_buf(),
            db_path: dir.path().join("idx.db"),
            // 错题本也必须指向临时目录 —— 否则测试会读(损坏时还会 rename)
            // 用户的真实 `~/Library/Application Support/exam-lookup-rs/wrong.json`。
            wrong_book_path: Some(dir.path().join("wrong.json")),
            auto_rebuild: false,
            ..Default::default()
        })
    }

    #[test]
    fn theme_roundtrip() {
        for t in [Theme::Light, Theme::Dark, Theme::System] {
            assert_eq!(AppSettings::theme_from_str(t.as_str()), t);
        }
        assert_eq!(AppSettings::theme_from_str("bogus"), Theme::System);
    }

    /// 测试的 AppState **不许**用用户的真实错题本。
    ///
    /// 旧实现里 `bootstrap_from` 无条件走 `WrongBookStore::load_or_default()`
    /// → `dirs::data_dir()/exam-lookup-rs/wrong.json`,**不可重定向**。
    /// 而文件损坏时 `load_from` 会把原始文件 **rename 成 `.corrupt` 备份**
    /// ⇒ 在真实文件恰好损坏的机器上,`cargo test` 会动用户的文件。
    /// 这条用例把「不许碰」钉住。
    #[test]
    fn test_state_uses_a_temp_wrong_book_not_the_users_real_one() {
        let dir = tempfile::tempdir().expect("tempdir");
        let s = test_state(&dir);
        let path = s.wrong_book.path();
        assert!(
            path.starts_with(dir.path()),
            "错题本必须落在临时目录里,实际:{path:?}(用户的真实数据在别处)"
        );
    }

    /// 给定一个**损坏**的错题本文件,加载时必须把它挪成 `.corrupt` 备份 ——
    /// 而且挪的必须是**给的那个路径**,不是用户的真实文件。
    #[test]
    fn corrupt_wrong_book_is_parked_at_the_given_path() {
        let dir = tempfile::tempdir().expect("tempdir");
        let wb_path = dir.path().join("wrong.json");
        std::fs::write(&wb_path, b"{ not json").expect("write corrupt");

        let s = AppState::bootstrap_from(AppSettings {
            data_root: dir.path().to_path_buf(),
            db_path: dir.path().join("idx.db"),
            wrong_book_path: Some(wb_path.clone()),
            auto_rebuild: false,
            ..Default::default()
        });

        assert!(
            !wb_path.exists(),
            "损坏的原始文件应被挪走(而不是留在原地等下次被覆盖)"
        );
        let backup = s
            .wrong_book
            .recovered_from_corrupt()
            .expect("损坏必须被报告");
        assert!(
            backup.starts_with(dir.path()),
            "备份必须落在临时目录里,实际:{backup:?}"
        );
    }

    #[test]
    fn wrong_book_default_is_empty() {
        let mut wb = WrongBook::default();
        assert!(wb.entries().is_empty());
        assert!(wb.add("q1", "src", "Q?", "A").is_ok());
        assert_eq!(wb.entries().len(), 1);
    }

    #[test]
    fn wrong_book_dedupes_by_question_id() {
        let mut wb = WrongBook::default();
        wb.add("q1", "src", "Q?", "A").unwrap();
        wb.add("q1", "src", "Q?", "B").unwrap();
        assert_eq!(wb.entries().len(), 1);
        assert_eq!(wb.entries()[0].my_answer, "B");
    }

    #[test]
    fn wrong_book_remove() {
        let mut wb = WrongBook::default();
        wb.add("q1", "src", "Q?", "A").unwrap();
        wb.remove("q1");
        assert!(wb.entries().is_empty());
    }

    #[test]
    fn wrong_book_export_json() {
        let mut wb = WrongBook::default();
        wb.add("q1", "src1", "Q?", "A").unwrap();
        wb.add("q2", "src2", "Q2?", "B").unwrap();
        let json = wb.export_json().unwrap();
        assert!(json.contains("q1"));
        assert!(json.contains("src1"));
        assert!(json.contains("q2"));
    }

    /// L1:默认 `db_path` 必须落在**应用数据目录**里,不能是相对路径。
    ///
    /// 旧实现是相对路径 `"questions.db"` —— 从 macOS `.app` bundle 启动时 CWD=`/`
    /// → 解析成 `/questions.db` → 建库/写入直接失败。
    #[test]
    fn default_db_path_is_absolute_and_inside_app_data_dir() {
        let s = AppSettings::default();
        assert!(
            s.db_path.is_absolute(),
            "db_path 必须是绝对路径,实际:{}",
            s.db_path.display()
        );
        assert_eq!(
            s.db_path.parent(),
            Some(app_data_dir().as_path()),
            "db_path 必须落在应用数据目录里"
        );
        assert!(
            s.db_path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .contains("questions"),
            "文件名应仍是 questions.db"
        );
    }

    /// L1:默认 `data_root` 不得写死**某个开发者**的家目录/项目目录。
    ///
    /// 正确的性质不是"路径里不含某个名字"(当前用户的家目录本来就可能叫那个名字),
    /// 而是:路径由**当前运行用户**推导出来 ⇒ 换台机器自动指向那个用户的目录。
    #[test]
    fn default_data_root_is_derived_from_the_current_user_home() {
        if std::env::var_os(ENV_DATA_ROOT).is_some() {
            return; // 环境变量覆盖时本断言不适用
        }
        let s = AppSettings::default();
        let text = s.data_root.to_string_lossy().to_string();
        assert!(s.data_root.is_absolute(), "data_root 必须是绝对路径:{text}");
        let home = dirs::home_dir().expect("当前用户家目录");
        // 关键不变式:**从当前用户的家目录推出来** —— 这才排除了「写死某台机器的路径」。
        // (不能断言「路径里不含 /Users/」:macOS 的家目录本身就是 /Users/<name>。)
        assert_eq!(
            s.data_root,
            home.join("x_videos-dowloads").join("exam-lookup"),
            "必须从**当前用户**家目录推导出**真实存在**的题库位置,\
             而不是写死某台机器的路径、也不是推导到一个哪儿都不存在的目录"
        );
    }

    /// 索引还没建(首次运行 / DB 文件是空的)时,状态必须是**可执行**的提示,
    /// 而不是一句原始 SQL 错误 `no such table: q`。
    ///
    /// 2026-11-21:用户在 GUI 里看到的就是那句原始 SQL 错误 —— 完全看不出该做什么。
    #[test]
    fn missing_index_reports_an_actionable_message_not_a_raw_sql_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let settings = AppSettings {
            data_root: dir.path().join("不存在的题库目录"),
            db_path: dir.path().join("fresh.db"),
            auto_rebuild: false,
            ..Default::default()
        };
        let state = AppState::bootstrap_from(settings);
        let msg = match state.db_status_snapshot() {
            DbStatus::Error(e) => e,
            other => panic!("应当是错误状态,实际:{other:?}"),
        };
        assert!(
            !msg.contains("no such table"),
            "不该把原始 SQL 错误透给用户:{msg}"
        );
        assert!(msg.contains("索引尚未建立"), "应说明索引没建:{msg}");
        assert!(msg.contains("重建索引"), "应告诉用户下一步做什么:{msg}");
        assert!(msg.contains("题库目录"), "题库目录不存在也要说出来:{msg}");
    }

    /// L1:`EXAM_LOOKUP_DATA_ROOT` 可覆盖默认 data_root(纯函数,不动进程环境变量)。
    #[test]
    fn default_data_root_honours_env_override() {
        let overridden =
            default_data_root_from(Some(std::ffi::OsString::from("/custom/data/root")));
        assert_eq!(overridden, PathBuf::from("/custom/data/root"));
        // 空值 → 回落当前用户家目录
        let empty = default_data_root_from(Some(std::ffi::OsString::from("")));
        assert!(
            empty.ends_with("exam-lookup"),
            "空的环境变量值应回落,实际:{}",
            empty.display()
        );
    }

    /// Phase M Step 1:auto_rebuild 默认 false(用户主动开)。
    #[test]
    fn auto_rebuild_default_is_false() {
        let s = AppSettings::default();
        assert!(!s.auto_rebuild);
    }

    /// Phase M Step 1:save → load 往返保留 auto_rebuild=true。
    ///
    /// 旧实现只测了内部 `RawSettings` 的 serde 层(因为 `dirs::config_dir()` 不可注入)。
    /// 现在路径 helper 可注入 ⇒ 测**真实的 save → load 全链路**。
    #[test]
    fn settings_roundtrip_with_auto_rebuild() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("settings.json");
        let s = AppSettings {
            theme: Theme::Dark,
            data_root: dir.path().join("banks"),
            db_path: dir.path().join("idx.db"),
            auto_rebuild: true,
            // 错题本路径不落盘 → 存进去再读出来应当是 None(默认值)
            wrong_book_path: None,
        };
        save_settings_at(&path, &s).expect("save");
        match load_settings_at(&path) {
            SettingsLoad::Loaded(back) => {
                assert_eq!(back.theme, Theme::Dark, "主题应保真");
                assert_eq!(back.data_root, s.data_root, "data_root 应保真");
                assert_eq!(back.db_path, s.db_path, "db_path 应保真");
                assert!(back.auto_rebuild, "auto_rebuild 应保真");
            }
            other => panic!("应加载成功,实际:{other:?}"),
        }
    }

    /// L2:"没有配置文件" 与 "配置文件损坏" 必须可区分。
    ///
    /// 旧实现两者都静默回落 `AppSettings::default()` ⇒ 调用方无法知道
    /// 手里这份默认配置是真的没有配置,还是配置读坏了。
    #[test]
    fn corrupt_settings_are_distinguishable_from_missing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("settings.json");

        // 没有文件 → Missing
        assert_eq!(load_settings_at(&path), SettingsLoad::Missing);

        // 截断的 JSON → Corrupt(不是 Loaded,也不是 Missing)
        let corrupt = r#"{"theme":"dark","data_root":"/x","db_path":"/y.db""#;
        std::fs::write(&path, corrupt).expect("write");
        match load_settings_at(&path) {
            SettingsLoad::Corrupt { path: p, reason } => {
                assert_eq!(p, path, "应报告出问题的文件路径");
                assert!(!reason.is_empty(), "应说明原因");
            }
            other => panic!("损坏文件必须识别为 Corrupt,实际:{other:?}"),
        }
    }

    /// L2:损坏的 settings.json **不能**在下次保存时被默认值静默替换。
    ///
    /// 旧实现的链条:读失败 → 回落默认值 → 用户点一次"保存" → 用户的真实配置
    /// (哪怕已经损坏、还可能手工救回)被默认值顶掉 —— 不可逆丢失。
    #[test]
    fn corrupt_settings_file_is_not_overwritten_by_defaults_on_save() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("settings.json");
        let corrupt = r#"{"theme":"dark","data_root":"/x","db_path":"/y.db""#;
        std::fs::write(&path, corrupt).expect("write");

        // 用默认值保存 → 必须被拒绝
        let err = save_settings_at(&path, &AppSettings::default())
            .expect_err("损坏的 settings.json 不得被覆盖");
        assert!(err.contains("损坏"), "错误信息应说明原因,实际:{err}");

        // 用户的原文件必须**逐字节**保留
        assert_eq!(
            std::fs::read_to_string(&path).expect("read"),
            corrupt,
            "用户的原文件必须逐字节保留"
        );
    }

    /// Phase M Step 1:老 settings.json 无 auto_rebuild 字段 → 解析时 `serde(default)` 兜底为 false。
    #[test]
    fn settings_legacy_without_auto_rebuild_defaults_false() {
        let legacy = r#"{"theme":"light","data_root":"/x","db_path":"/y.db"}"#;
        let parsed: RawSettings = serde_json::from_str(legacy).expect("parse legacy");
        assert!(!parsed.auto_rebuild, "缺失字段应默认为 false");
    }

    // ── Phase M Step 2:rebuild_lock + watcher 集成测试 ──

    /// rebuild_lock 防并发:持有锁时,第二个 try_lock 应返 Err。
    #[test]
    fn rebuild_lock_prevents_concurrent_rebuilds() {
        let dir = tempfile::tempdir().expect("tempdir");
        let s = test_state(&dir);
        // 模拟"有一个长跑 rebuild 持有锁"
        let _held = s.rebuild_lock.try_lock().expect("first lock acquired");
        // 第二个 try_lock 必须失败
        let second = s.rebuild_lock.try_lock();
        assert!(second.is_err(), "持锁时第二个 try_lock 应返 Err");
        // 释放后能再锁
        drop(_held);
        let third = s.rebuild_lock.try_lock();
        assert!(third.is_ok(), "释放后应能再锁");
    }

    /// 「重建索引」这条链路的**成功路径**:按钮 → 后台线程 → `rebuild_index` →
    /// 换连接 → 状态变 Ready → **检索真的查得到东西**。
    ///
    /// 此前只有「锁」(并发)与「分类器」(`classify_rebuild_result`)被测过,
    /// **重建成功这条主路径没有测试** —— 而它正是 Settings 里那个按钮做的事
    /// (`ui/settings.rs` 的 onclick:后台线程调 `state.rebuild_index(&root, &dbp)`)。
    /// 2026-11-21 的 GUI 烟测因为窗口拿不到焦点没能点完这条链路,这里用无头方式补上:
    /// 少的只有「DOM 点击 → 线程」那一层。
    #[test]
    fn rebuild_success_makes_the_index_queryable_and_status_ready() {
        let dir = tempfile::tempdir().expect("tempdir");
        // 一个最小但合法的题库(与 json_banks 的契约一致)
        let banks = dir.path().join("banks");
        std::fs::create_dir_all(&banks).expect("mkdir banks");
        std::fs::write(
            banks.join("t.json"),
            r#"{"meta":{"title":"T"},"questions":[
                {"id":"q1","number":1,"type":"single","typeLabel":"单选",
                 "question":"网络安全基础","options":[{"key":"A","text":"对"}],
                 "answerKeys":["A"],"answerText":["对"],"analysis":"","topic":"","srcBank":"t"}
            ]}"#,
        )
        .expect("write bank");
        let db_path = dir.path().join("index.db");
        let settings = AppSettings {
            data_root: dir.path().to_path_buf(),
            db_path: db_path.clone(),
            auto_rebuild: false,
            ..Default::default()
        };
        let state = AppState::bootstrap_from(settings);

        // 重建前:索引还没建 ⇒ 状态是错误(而不是 Ready)
        assert!(
            matches!(state.db_status_snapshot(), DbStatus::Error(_)),
            "重建前应当是错误状态(索引尚未建立),实际:{:?}",
            state.db_status_snapshot()
        );

        // 按钮做的事(去掉 UI 线程那一层)
        let stats = state
            .rebuild_index(dir.path(), &db_path)
            .expect("重建应当成功");
        assert_eq!(stats.questions, 1, "应当索引进 1 道题");

        // 状态变 Ready,题数对得上
        match state.db_status_snapshot() {
            DbStatus::Ready { questions } => assert_eq!(questions, 1, "Ready 里的题数应为 1"),
            other => panic!("重建后应当是 Ready,实际:{other:?}"),
        }

        // 关键:重建后的连接真的能检索到东西(**换了连接 ≠ 换了数据**)
        let hits = state
            .search("网络安全", None, 5)
            .expect("重建后检索应当成功");
        assert_eq!(hits.len(), 1, "重建后应当能检索到那道题,实际:{hits:?}");
    }

    /// ensure_watcher 幂等:调两次,第二次是 no-op(不应 double-spawn)。
    #[test]
    fn ensure_watcher_is_idempotent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("test.db");
        let s = test_state(&dir);
        // 改 settings 的 data_root 指向 tempdir(否则 watch() 会报目录不存在)
        {
            let mut g = s.settings.write().expect("settings lock");
            g.data_root = dir.path().to_path_buf();
            g.db_path = db_path.clone();
        }
        // 第一次:启动成功
        s.ensure_watcher().expect("first ensure");
        assert!(s.watcher.lock().unwrap().is_some(), "启动后 slot 应 Some");
        // 第二次:no-op
        s.ensure_watcher().expect("second ensure (idempotent)");
        // 句柄数仍是 1(没有 double-spawn)
        assert!(s.watcher.lock().unwrap().is_some());
        // 清理:停 watcher 避免测试结束时的孤儿线程
        s.stop_watcher();
    }

    /// stop_watcher 清空 slot + 置 enabled=false。
    #[test]
    fn stop_watcher_clears_handle() {
        let dir = tempfile::tempdir().expect("tempdir");
        let s = test_state(&dir);
        {
            let mut g = s.settings.write().expect("settings lock");
            g.data_root = dir.path().to_path_buf();
        }
        s.ensure_watcher().expect("start");
        assert!(s.is_watcher_enabled(), "start 后 enabled=true");
        assert!(s.watcher.lock().unwrap().is_some());
        s.stop_watcher();
        assert!(!s.is_watcher_enabled(), "stop 后 enabled=false");
        assert!(s.watcher.lock().unwrap().is_none(), "stop 后 slot 应 None");
    }

    /// Phase M Step 4:bootstrap_with auto_rebuild=true → 启 watcher;auto_rebuild=false → 不启。
    #[test]
    fn bootstrap_with_auto_rebuild_starts_watcher() {
        let dir = tempfile::tempdir().expect("tempdir");
        let settings = AppSettings {
            data_root: dir.path().to_path_buf(),
            db_path: dir.path().join("test.db"),
            auto_rebuild: true,
            ..Default::default()
        };
        let s = AppState::bootstrap_from(settings);
        assert!(
            s.is_watcher_enabled(),
            "auto_rebuild=true → bootstrap 启 watcher"
        );
        assert!(s.watcher.lock().unwrap().is_some());
        s.stop_watcher(); // 清理
    }

    /// Phase M Step 4:bootstrap_with auto_rebuild=false → 不启 watcher。
    #[test]
    fn bootstrap_without_auto_rebuild_does_not_start_watcher() {
        let dir = tempfile::tempdir().expect("tempdir");
        let settings = AppSettings {
            data_root: dir.path().to_path_buf(),
            db_path: dir.path().join("test.db"),
            auto_rebuild: false,
            ..Default::default()
        };
        let s = AppState::bootstrap_from(settings);
        assert!(
            !s.is_watcher_enabled(),
            "auto_rebuild=false → bootstrap 不启 watcher"
        );
        assert!(s.watcher.lock().unwrap().is_none());
    }

    /// Phase M Step 4:bootstrap_with auto_rebuild=true 但 data_root 目录消失 → 不 panic。
    #[test]
    fn bootstrap_handles_missing_data_root_gracefully() {
        let dir = tempfile::tempdir().expect("tempdir");
        // 立刻删掉 data_root 模拟"目录消失"
        let nonexistent = dir.path().join("does_not_exist");
        let settings = AppSettings {
            data_root: nonexistent,
            db_path: dir.path().join("test.db"),
            auto_rebuild: true,
            ..Default::default()
        };
        // 不应 panic
        let s = AppState::bootstrap_from(settings);
        // watcher 启动失败 → slot 应仍 None(因为 ensure_watcher 返 Err 后未存 handle)
        assert!(!s.is_watcher_enabled(), "启动失败 → enabled=false");
        assert!(s.watcher.lock().unwrap().is_none(), "启动失败 → slot=None");
    }

    /// Phase M+:sync_watcher(true) 在 data_root 变化后强制重启,slot 仍 Some。
    #[test]
    fn sync_watcher_restarts_after_data_root_change() {
        let dir_a = tempfile::tempdir().expect("tempdir A");
        let dir_b = tempfile::tempdir().expect("tempdir B");
        let s = test_state(&dir_a);
        // 初始启 watcher → 监听 dir_a
        {
            let mut g = s.settings.write().expect("settings lock");
            g.data_root = dir_a.path().to_path_buf();
        }
        s.ensure_watcher().expect("start with A");
        assert!(s.watcher.lock().unwrap().is_some());

        // 改 settings.data_root → dir_b
        {
            let mut g = s.settings.write().expect("settings lock");
            g.data_root = dir_b.path().to_path_buf();
        }

        // sync_watcher(true) → 强制重启,新线程监听 dir_b
        s.sync_watcher(true);
        assert!(s.is_watcher_enabled(), "sync(true) 后 enabled=true");
        assert!(
            s.watcher.lock().unwrap().is_some(),
            "sync(true) 后 slot 仍 Some(新 handle)"
        );

        // 清理
        s.stop_watcher();
    }

    /// Phase M+:sync_watcher(false) 停 watcher,即使之前在跑。
    #[test]
    fn sync_watcher_disabled_stops_running() {
        let dir = tempfile::tempdir().expect("tempdir");
        let s = test_state(&dir);
        {
            let mut g = s.settings.write().expect("settings lock");
            g.data_root = dir.path().to_path_buf();
        }
        s.ensure_watcher().expect("start");
        assert!(s.is_watcher_enabled());
        s.sync_watcher(false);
        assert!(!s.is_watcher_enabled(), "sync(false) 后 enabled=false");
        assert!(s.watcher.lock().unwrap().is_none());
    }

    // ── L8:重建错误类型化 ────────────────────────────────────────────

    /// L8:重建结果的处置**只依赖错误变体**,不依赖文案。
    ///
    /// 旧实现:watcher 用 `Err(e) if e == "已有重建在进行"` 判别 ——
    /// 改一次文案就静默改一次控制流。这里断言:一个**文案与"重建中"一字不差**
    /// 的其它错误,必须判为**失败**而不是**跳过**(旧实现会误判成跳过)。
    #[test]
    fn rebuild_outcome_is_decided_by_variant_not_by_wording() {
        // 正在重建 → 跳过
        assert_eq!(
            classify_rebuild_result(Err(RebuildError::RebuildInProgress)),
            RebuildOutcome::Skipped
        );
        // 冒名顶替者:文案与 `RebuildInProgress` 的 Display 完全一致,变体不同。
        // `RebuildError` 现在带 `#[source]`(不再是 Clone),所以用闭包造两份等价实例。
        let impostor = || RebuildError::RebuildFailed {
            data_root: PathBuf::from("/tmp/data-root"),
            // 源错误的文案与 `RebuildInProgress` 一字不差 —— 但变体不同
            source: EngineError::Other("已有重建正在进行".into()),
        };
        assert_eq!(
            classify_rebuild_result(Err(impostor())),
            RebuildOutcome::Failed(impostor().to_string()),
            "只有 RebuildInProgress 变体才跳过;文案相同不得改变控制流"
        );
    }

    /// L8:重建"正在进行"必须走**跳过**分支(而不是失败分支)。
    #[test]
    fn rebuild_in_progress_is_skipped_not_failed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let s = test_state(&dir);
        // 占住 rebuild_lock → 重建请求必须被判为"正在进行"
        let held = s.rebuild_lock.try_lock().expect("锁住");
        let r = s.rebuild_index(dir.path(), &dir.path().join("idx.db"));
        assert!(
            matches!(&r, Err(RebuildError::RebuildInProgress)),
            "应判为重建中,实际:{r:?}"
        );
        assert_eq!(classify_rebuild_result(r), RebuildOutcome::Skipped);
        drop(held);
    }

    // ── P1-3:watcher 代际隔离 + 真正 join ──────────────────────────────

    /// 写一个最小 bank JSON 到 `<root>/banks/<name>.json`。
    fn write_bank(root: &Path, name: &str, stem: &str) {
        let banks = root.join("banks");
        std::fs::create_dir_all(&banks).expect("mkdir banks");
        let json = format!(
            r#"{{"meta": {{"title": "{name}"}}, "questions": [{{"id": "{name}-1", "number": 1, "type": "single", "question": "{stem}", "answerKeys": ["A"]}}]}}"#
        );
        std::fs::write(banks.join(format!("{name}.json")), json).expect("write bank");
    }

    /// 当前 DB 的 `q` 表里是否有题干包含 `needle` 的题。
    fn db_has_question(state: &AppState, needle: &str) -> bool {
        let Ok(guard) = state.db.lock() else {
            return false;
        };
        let Some(conn) = guard.as_ref() else {
            return false;
        };
        conn.query_row(
            "SELECT count(*) FROM q WHERE question LIKE ?1",
            [format!("%{needle}%")],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| n > 0)
        .unwrap_or(false)
    }

    /// 轮询直到 `f` 为真或超时。
    fn wait_until<F: FnMut() -> bool>(mut f: F, timeout: Duration) -> bool {
        let deadline = std::time::Instant::now() + timeout;
        while std::time::Instant::now() < deadline {
            if f() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        f()
    }

    /// P1-3 回归:停旧代 + 启新代后,**旧代不得复活**。
    ///
    /// 修复前:所有代共用 `watcher_enabled` 一个 `AtomicBool`。
    /// `stop_watcher` 置 false → `ensure_watcher` 置回 true → 旧代线程的
    /// `while enabled.load()` 又为真 → 旧代继续用**旧 data_root** 重建索引,
    /// 把新一代的结果覆盖掉(用户改了 data_root,索引却被"旧路径"顶回来)。
    ///
    /// 本测试用真实 FS 事件驱动:切到新 data_root 之后,旧 data_root 的改动
    /// **不应**再触发任何重建。
    #[test]
    fn old_watcher_generation_does_not_rebuild_after_restart() {
        let dir_a = tempfile::tempdir().expect("A");
        let dir_b = tempfile::tempdir().expect("B");
        let db_path = dir_a.path().join("idx.db");

        write_bank(dir_a.path(), "a", "AAA 题干");
        write_bank(dir_b.path(), "b", "BBB 题干");

        let settings = AppSettings {
            data_root: dir_a.path().to_path_buf(),
            db_path,
            auto_rebuild: false,
            ..Default::default()
        };
        let s = AppState::bootstrap_from(settings);
        s.ensure_watcher().expect("gen1 启动");

        // gen1 监听 A → 改 A → 应重建出 "AAA 题干"
        write_bank(dir_a.path(), "a2", "AAA 题干");
        assert!(
            wait_until(|| db_has_question(&s, "AAA 题干"), Duration::from_secs(15)),
            "gen1 应被 A 的文件变化触发重建"
        );

        // 切到 B → 强制重启 watcher(gen2 监听 B)
        {
            let mut g = s.settings.write().expect("settings lock");
            g.data_root = dir_b.path().to_path_buf();
        }
        s.sync_watcher(true);
        assert!(s.is_watcher_enabled(), "sync(true) 后 watcher 应在跑");

        // gen2 监听 B → 改 B → 重建来源应是 B(DB 里不再有 A 的题)
        write_bank(dir_b.path(), "b2", "BBB 题干");
        assert!(
            wait_until(|| db_has_question(&s, "BBB 题干"), Duration::from_secs(15)),
            "gen2 应被 B 的文件变化触发重建"
        );
        assert!(
            !db_has_question(&s, "AAA 题干"),
            "重建来源应是 B —— DB 里不该再有 A 的题"
        );

        // 关键回归:改**旧** data_root A ——
        // 旧代若复活,会用 A 重建,把新索引顶掉(旧实现必红)。
        write_bank(dir_a.path(), "a3", "AAA 题干");
        std::thread::sleep(Duration::from_secs(3));
        assert!(
            !db_has_question(&s, "AAA 题干"),
            "旧代复活了:旧 data_root 的改动触发了重建(P1-3 未修)"
        );

        s.stop_watcher();
    }

    /// P1-3 契约:`stop_watcher` 返回时,旧代线程必须**已经退出**(真正 join,不是 detach)。
    ///
    /// 探针:消费线程持有 `AppState` 副本 → 线程退出才会 drop 掉那份副本,
    /// `Arc::strong_count(&state.db)` 才会回落到基线。
    ///
    /// 修复前:`stop_watcher` 只把 handle 从 slot take 掉 → 线程 detach 继续跑;
    /// 且共享的 `watcher_enabled` 被新一代置回 true → 旧代**永远**活着
    /// → strong_count 永远多 1 → 红。
    #[test]
    fn stop_watcher_joins_the_previous_generation() {
        let dir = tempfile::tempdir().expect("tempdir");
        let s = AppState::bootstrap_from(AppSettings {
            data_root: dir.path().to_path_buf(),
            db_path: dir.path().join("idx.db"),
            auto_rebuild: false,
            ..Default::default()
        });
        let base = Arc::strong_count(&s.db);

        s.ensure_watcher().expect("gen1");
        assert_eq!(
            Arc::strong_count(&s.db),
            base + 1,
            "消费线程应持有 AppState 副本"
        );

        // 停旧代 + 启新代:此时活着的消费线程应**只有**新代
        s.stop_watcher();
        s.ensure_watcher().expect("gen2");
        assert_eq!(
            Arc::strong_count(&s.db),
            base + 1,
            "旧代必须已 join 退出(否则它还活着 → 会用旧 data_root 覆盖新索引)"
        );

        s.stop_watcher();
        assert_eq!(
            Arc::strong_count(&s.db),
            base,
            "全部停完后不应有任何消费线程存活"
        );
    }

    /// H4 直接可观测:停旧代 + 启新代(`sync_watcher(true)`)后,
    /// **旧代自己的停止标志**必须已被置位 —— 即旧代确实走了。
    ///
    /// 旧实现(共享 `watcher_enabled` 一个标志):`stop_watcher` 置 false 后,
    /// `ensure_watcher` 又把**同一个** flag 置回 true → 旧代线程的
    /// `while enabled.load()` 再次为真 → **旧代复活**,继续用旧 data_root
    /// 重建索引,把新一代的结果覆盖掉。本测试断言旧代标志为"已停止",
    /// 共享标志实现下这里必然失败。
    #[test]
    fn old_generation_stop_flag_is_set_after_restart() {
        let dir = tempfile::tempdir().expect("tempdir");
        let s = test_state(&dir);
        let base = Arc::strong_count(&s.db);

        s.ensure_watcher().expect("gen1");
        // 抓住**这一代自己的**停止标志(共享标志实现下没有这个 per-generation 标志)
        let gen1_stop = {
            let guard = s.watcher.lock().expect("watcher lock");
            guard.as_ref().expect("gen1 slot").stop.clone()
        };
        assert!(
            !gen1_stop.load(Ordering::Relaxed),
            "运行中的代不应处于'已请求停止'状态"
        );
        assert_eq!(
            Arc::strong_count(&s.db),
            base + 1,
            "gen1 线程应持有 AppState 副本"
        );

        // 停旧代 + 启新代(正是 Settings 里改 data_root 走的路径)
        s.sync_watcher(true);

        assert!(
            gen1_stop.load(Ordering::Relaxed),
            "旧代的停止标志必须被置位 —— 共享标志实现下这里会是 false(旧代复活)"
        );
        assert_eq!(
            Arc::strong_count(&s.db),
            base + 1,
            "旧代必须已退出(只剩新代活着)"
        );

        s.stop_watcher();
        assert_eq!(
            Arc::strong_count(&s.db),
            base,
            "全部停完后不应有任何消费线程存活"
        );
    }
}
