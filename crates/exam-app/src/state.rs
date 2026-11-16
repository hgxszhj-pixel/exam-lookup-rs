//! 全局状态:DB 连接 / 设置 / 主题 / 错题本。

use crate::wrongbook::WrongBookStore;
use exam_engine::watcher::DataRootWatcher;
use exam_engine::{BuildStats, CardHit, EngineError, IndexBuilder, SearchHit, SearchQuery};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread::JoinHandle;
use std::time::Duration;

/// 当前 Unix 秒数。
pub fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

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
    /// data_root 文件变化时是否自动 rebuild_index(Phase M)
    pub auto_rebuild: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            data_root: default_data_root(),
            db_path: default_db_path(),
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
fn default_data_root_from(env: Option<std::ffi::OsString>) -> PathBuf {
    if let Some(v) = env {
        if !v.is_empty() {
            return PathBuf::from(v);
        }
    }
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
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
/// 「加载中」改用 [`AppState::loading`] 这个独立标志表达(见 R-025 报告)。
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
    /// **加载中**标志(重建/建库进行中)。
    ///
    /// `DbStatus` 加 `Loading` 变体会打破 `ui/{ask,shell,settings}.rs` 的穷尽匹配,
    /// 而那三个文件不归本文件所有 —— 所以"加载中"用独立标志表达。
    /// UI 读 [`AppState::is_loading`] 即可显示 spinner/"加载中…"。
    pub loading: Arc<AtomicBool>,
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
        let wrong_book = WrongBookStore::load_or_default();
        let db_path = settings.db_path.clone();
        let db: Arc<Mutex<Option<Connection>>> = Arc::new(Mutex::new(None));
        // 父目录可能还不存在(首次运行 + 默认路径在应用数据目录里)→ 先建出来。
        if let Some(parent) = db_path.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = std::fs::create_dir_all(parent);
            }
        }
        let status = match Connection::open(&db_path) {
            Ok(c) => {
                let s = match count_questions(&c) {
                    Ok(n) => DbStatus::Ready {
                        questions: n as usize,
                    },
                    Err(e) => DbStatus::Error(format!("读取 DB 失败:{e}")),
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
            loading: Arc::new(AtomicBool::new(false)),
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

    #[allow(dead_code)] // 留作未来 GUI:目前**没有**调用方(ui/ 直接用 `conn()`)
    pub fn with_conn<F, R>(&self, f: F) -> Result<R, String>
    where
        F: FnOnce(&Connection) -> R,
    {
        let guard = self.db.lock().map_err(|e| e.to_string())?;
        let conn = guard.as_ref().ok_or_else(|| "DB 未就绪".to_string())?;
        Ok(f(conn))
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

    /// 是否正在重建/加载(UI 显示"加载中…")。
    #[allow(dead_code)] // ui/ 尚未接入(DbStatus 加 Loading 变体会打破 ui 的穷尽匹配)
    pub fn is_loading(&self) -> bool {
        self.loading.load(Ordering::Relaxed)
    }

    /// 从 `data_root`(bank JSON + crawl 目录)重建索引到 `db_path`。
    ///
    /// UI 入口 —— 错误转 `String`(保持既有调用面 `Err(e) => e` 不变)。
    /// 内部逻辑见 [`AppState::rebuild_index_typed`](类型化错误)。
    ///
    /// Phase H:SettingsPage "Rebuild now" 按钮 + 真实数据 E2E 入口。
    ///
    /// Phase M:用 `rebuild_lock.try_lock()` 防并发 — 用户点按钮 + watcher 线程 + bootstrap
    /// 同时只一个能跑。锁不上立即返 Err,UI 显示"重建中…"(而不是阻塞 UI 线程)。
    pub fn rebuild_index(&self, data_root: &Path, db_path: &Path) -> Result<BuildStats, String> {
        self.rebuild_index_typed(data_root, db_path)
            .map_err(|e| e.to_string())
    }

    /// 重建索引 —— **类型化**错误版本。
    ///
    /// 控制流(跳过 vs 失败)只允许依赖 [`RebuildError`] 的**变体**;
    /// 文案只用于日志/展示。旧实现返回裸 `String`,watcher 靠
    /// `Err(e) if e == "已有重建在进行"` 判别 —— 改一次文案就静默改一次控制流(L8)。
    pub fn rebuild_index_typed(
        &self,
        data_root: &Path,
        db_path: &Path,
    ) -> Result<BuildStats, RebuildError> {
        let _guard = self
            .rebuild_lock
            .try_lock()
            .map_err(|_| RebuildError::RebuildInProgress)?;
        // 标记"加载中"(UI 显示 spinner/"加载中…")
        self.loading.store(true, Ordering::Relaxed);
        let out = self.rebuild_and_swap(data_root, db_path);
        self.loading.store(false, Ordering::Relaxed);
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
        let mut builder = IndexBuilder::open(db_path).map_err(|e| {
            RebuildError::OpenIndexFailed(format!("{} ({e})", db_path.display()))
        })?;
        let stats = builder.rebuild(data_root).map_err(|e| {
            RebuildError::RebuildFailed(format!("{e} (data_root={})", data_root.display()))
        })?;

        // 2. 打开新的 readonly 连接 + 写回 self.db
        let new_conn = Connection::open_with_flags(
            db_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
        )
        .map_err(|e| RebuildError::OpenReadonlyFailed(e.to_string()))?;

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
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RebuildError {
    /// 已有重建正在进行(并发保护触发)。
    ///
    /// **单位变体**:不带文案 —— 没有可改的字面量,也就没有文案漂移。
    RebuildInProgress,
    /// 打开索引文件失败。
    OpenIndexFailed(String),
    /// 重建索引失败。
    RebuildFailed(String),
    /// 重建后打开只读连接失败。
    OpenReadonlyFailed(String),
    /// 内部锁中毒。
    LockPoisoned(String),
}

impl std::fmt::Display for RebuildError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::RebuildInProgress => write!(f, "已有重建正在进行"),
            Self::OpenIndexFailed(m) => write!(f, "打开索引文件失败:{m}"),
            Self::RebuildFailed(m) => write!(f, "重建索引失败:{m}"),
            Self::OpenReadonlyFailed(m) => write!(f, "重建后打开只读连接失败:{m}"),
            Self::LockPoisoned(m) => write!(f, "锁状态异常:{m}"),
        }
    }
}

impl std::error::Error for RebuildError {}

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
/// 这是 watcher 的**唯一**决策点:生产端(`rebuild_index_typed`)只产类型化错误,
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
                match classify_rebuild_result(state.rebuild_index_typed(&data_root, &db_path)) {
                    RebuildOutcome::Rebuilt {
                        banks,
                        questions,
                        cards,
                        errors,
                    } => tracing::info!(
                        banks,
                        questions,
                        cards,
                        errors,
                        "watcher 触发自动重建完成"
                    ),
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
    write_file_atomic(path, json.as_bytes())
        .map_err(|e| format!("写入设置失败:{} ({e})", path.display()))
}

/// 原子写:先写同目录临时文件,再 rename 覆盖。
///
/// 避免"写到一半崩了 → settings.json 截断 → 既读不出来、又被 `save_settings_at`
/// 拒绝 → 用户再也存不了设置"的死锁。
fn write_file_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "settings.json".to_string());
    let tmp = path.with_file_name(format!(".{file_name}.tmp"));
    std::fs::write(&tmp, bytes)?;
    match std::fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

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
            s.db_path.file_name().unwrap().to_string_lossy().contains("questions"),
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
        assert!(
            !text.contains("x_videos-dowloads"),
            "不得写死某个开发者的项目目录:{text}"
        );
        assert!(s.data_root.is_absolute(), "data_root 必须是绝对路径:{text}");
        let home = dirs::home_dir().expect("当前用户家目录");
        assert_eq!(
            s.data_root,
            home.join("exam-lookup"),
            "必须从**当前用户**家目录推导,而不是写死某台机器的路径"
        );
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
        // 冒名顶替者:文案与 `RebuildInProgress` 的 Display 完全一致,变体不同
        let impostor = RebuildError::RebuildFailed("已有重建正在进行".into());
        assert_eq!(
            classify_rebuild_result(Err(impostor.clone())),
            RebuildOutcome::Failed(impostor.to_string()),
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
        let r = s.rebuild_index_typed(dir.path(), &dir.path().join("idx.db"));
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
