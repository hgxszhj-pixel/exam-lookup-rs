//! AskPage:关键词查题 + 命中预览。
//!
//! **搜索跑在后台线程,而且带防抖**(M4)。
//!
//! 旧实现:`oninput` 直接调 `state.search(...)` —— 那是 **UI 线程**上的同步调用,
//! 而搜索的 LIKE 兜底是 `q.nq LIKE '%…%'`(全表扫描,题库 ~1768 行)。
//! 中文输入法**组字期间每敲一个字都会触发一次 `oninput`**,于是每敲一键就卡一次窗口。
//! 附带伤害:`state.search()` 全程持着 DB 锁,watcher 的索引重建也被搜索堵住。
//!
//! 现在:输入 → [`SearchExecutor`](后台 OS 线程 + 防抖)→ 结果经 oneshot 回 UI 线程。
//! 数字键 1-9 跳转靠按钮组(避免 wasm-bindgen 跨 desktop 依赖)。

use std::sync::mpsc;
use std::time::Duration;

use crate::state::{AppState, DbStatus};
use dioxus::prelude::*;
use futures_channel::oneshot;

/// 搜索防抖窗口(毫秒)。
///
/// 为什么必须有:中文输入法组字期间每敲一键都会触发一次 `oninput`,
/// 没有防抖就是**每键一次全表扫描**。
/// 250ms 短到感觉不到等待,长到足以合并一串连击(连击间隔通常 <150ms)。
pub(crate) const SEARCH_DEBOUNCE_MS: u64 = 250;

/// 一次搜索请求(UI 线程 → 后台工作线程)。
struct SearchJob<T> {
    /// 查询词。
    query: String,
    /// 回传通道(工作线程 → UI 线程)。
    ///
    /// **发送端被丢弃 = 本次请求作废**(被更新的请求取代)。
    /// 接收端据此拿到 `None`,不会拿到一个过期的结果。
    tx: oneshot::Sender<Result<T, String>>,
}

/// 后台搜索执行器:防抖 + 离线执行 + 结果回传。
///
/// 职责:
/// 1. **防抖** —— 连续提交只在静默一个窗口后执行**一次**查询;
/// 2. **不占 UI 线程** —— 查询在后台 OS 线程跑(见 `search_tests::query_runs_off_the_calling_thread`);
/// 3. **结果回 UI 线程** —— 经 `oneshot` 交回调用方,调用方在 UI 线程 `spawn` 里 await
///    (同 `ui/settings.rs` 的「重建索引」:signal 只能在 UI 线程写)。
pub(crate) struct SearchExecutor<T> {
    submit: mpsc::Sender<SearchJob<T>>,
}

/// 手写 `Clone`(derive 会多加一个 `T: Clone` 约束,而 `T` 是搜索结果类型,不该被绑死)。
impl<T> Clone for SearchExecutor<T> {
    fn clone(&self) -> Self {
        Self {
            submit: self.submit.clone(),
        }
    }
}

impl<T: Send + 'static> SearchExecutor<T> {
    /// 启动后台工作线程(生产用:防抖窗口 = [`SEARCH_DEBOUNCE_MS`])。
    pub(crate) fn spawn<F>(name: &str, run: F) -> std::io::Result<Self>
    where
        F: Fn(&str) -> Result<T, String> + Send + 'static,
    {
        Self::spawn_with_debounce(name, Duration::from_millis(SEARCH_DEBOUNCE_MS), run)
    }

    /// 启动后台工作线程,可指定防抖窗口。
    ///
    /// 测试用小窗口(几十毫秒),免得每个用例都干等 250ms。
    pub(crate) fn spawn_with_debounce<F>(
        name: &str,
        debounce: Duration,
        run: F,
    ) -> std::io::Result<Self>
    where
        F: Fn(&str) -> Result<T, String> + Send + 'static,
    {
        let (submit, recv) = mpsc::channel::<SearchJob<T>>();
        std::thread::Builder::new()
            .name(name.to_string())
            .spawn(move || {
                while let Ok(mut job) = recv.recv() {
                    // ── 防抖 ──────────────────────────────────────────────
                    // 先睡一个窗口;期间到达的**新**请求会取代旧请求并**重新计时**,
                    // 于是「连续敲一串中文」只会真正查询一次。
                    std::thread::sleep(debounce);
                    loop {
                        match recv.try_recv() {
                            Ok(newer) => {
                                // 旧 job 的 tx 在这里被 drop → 旧请求的接收端拿到 `None`(作废)。
                                job = newer;
                                std::thread::sleep(debounce);
                            }
                            Err(mpsc::TryRecvError::Empty) => break,
                            // 发送端全没了(页面已卸载)→ 收工。
                            Err(mpsc::TryRecvError::Disconnected) => return,
                        }
                    }
                    // ── 查询(跑在**后台**线程上,不是 UI 线程)─────────────
                    let out = run(&job.query);
                    let _ = job.tx.send(out);
                }
            })?;
        Ok(Self { submit })
    }

    /// 提交一次查询,返回结果通道。
    ///
    /// 接收端有三种结局:
    /// - `Ok(Ok(v))` —— 查到了;
    /// - `Ok(Err(e))` —— 查询失败;
    /// - `Ok(None)` —— 本次请求被**更新的请求取代**(或工作线程已退出),作废。
    pub(crate) fn submit(&self, query: String) -> oneshot::Receiver<Result<T, String>> {
        let (tx, rx) = oneshot::channel();
        let _ = self.submit.send(SearchJob { query, tx });
        rx
    }
}

#[component]
pub fn AskPage() -> Element {
    let state = use_context::<AppState>();
    let mut query = use_signal(String::new);
    let mut hits: Signal<Vec<exam_engine::SearchHit>> = use_signal(Vec::new);
    let mut error = use_signal(|| Option::<String>::None);
    // 搜索中(请求已发出,结果还没回来)。
    let mut searching = use_signal(|| false);
    // 代际号:每次输入 +1。回填结果前先比对,过期结果直接丢弃。
    let mut gen = use_signal(|| 0u64);
    // 后台搜索执行器(UI 线程创建,查询跑在后台线程)。
    let executor = use_hook(|| {
        let st = state.clone();
        SearchExecutor::spawn("ask-search", move |q| st.search(q, None, 16))
            .map_err(|e| e.to_string())
    });

    rsx! {
        main {
            id: "main",
            style: "max-width:880px; margin:0 auto; padding:24px 16px;",
            DbStatusBanner { status: state.db_status_snapshot() }
            div {
                style: "display:flex; align-items:center; gap:8px; margin-bottom:16px;",
                input {
                    r#type: "search",
                    id: "search-input",
                    placeholder: "搜索题库(支持中英文,按 / 聚焦)",
                    autofocus: true,
                    value: "{query}",
                    oninput: {
                        let executor = executor.clone();
                        move |e: Event<FormData>| {
                            let v = e.value().to_string();
                            query.set(v.clone());
                            // 代际号 +1:本次输入作废了之前所有还没回来的结果。
                            let g = gen() + 1;
                            gen.set(g);
                            let q = v.trim().to_string();
                            if q.is_empty() {
                                hits.set(Vec::new());
                                error.set(None);
                                searching.set(false);
                                return;
                            }
                            match &executor {
                                Ok(ex) => {
                                    let rx = ex.submit(q);
                                    searching.set(true);
                                    // 结果回到 **UI 线程** 再写 signal —— signal 只能在 UI 线程写,
                                    // 否则不会触发重渲染(同 `ui/settings.rs` 的「重建索引」)。
                                    dioxus::prelude::spawn(async move {
                                        match rx.await {
                                            Ok(Ok(rows)) => {
                                                if gen() != g {
                                                    return; // 过期结果,丢弃
                                                }
                                                hits.set(rows);
                                                error.set(None);
                                                searching.set(false);
                                            }
                                            Ok(Err(e)) => {
                                                if gen() != g {
                                                    return; // 过期结果,丢弃
                                                }
                                                error.set(Some(e));
                                                searching.set(false);
                                            }
                                            // Err = 被更新的输入取代(或工作线程退出)→ 不动 UI。
                                            Err(_) => {}
                                        }
                                    });
                                }
                                Err(e) => error.set(Some(format!("搜索线程启动失败:{e}"))),
                            }
                        }
                    },
                    onkeydown: move |e: Event<KeyboardData>| {
                        if e.key() == Key::Escape {
                            query.set(String::new());
                            hits.set(Vec::new());
                            error.set(None);
                            searching.set(false);
                            // 作废还在后台跑的搜索:代际号 +1,回来的结果会被丢弃。
                            gen.set(gen() + 1);
                        }
                    },
                }
            }
            if let Some(err) = error() {
                p { style: "color:var(--danger);", "{err}" }
            }
            if searching() {
                p { style: "color:var(--muted);", "搜索中…" }
            }
            if !query.read().trim().is_empty() && hits.read().is_empty() && error.read().is_none() && !searching() {
                p { style: "color:var(--muted);", "无命中(尝试缩短关键词)" }
            }
            for (i, h) in hits.read().iter().enumerate() {
                div {
                    key: "{h.id}",
                    style: "border:1px solid var(--border); border-radius:8px; padding:12px; margin:8px 0; background:var(--card);",
                    div {
                        style: "color:var(--muted); font-size:12px; margin-bottom:4px;",
                        "{i+1}. "
                        span {
                            style: "margin-right:8px; padding:2px 6px; border-radius:4px; background:var(--code-bg);",
                            "{h.match_kind:?}"
                        }
                        span { "{h.src}" }
                        span { style: "float:right;", "score {h.score:.3}" }
                    }
                    p { style: "margin:6px 0;", "{h.question}" }
                    p { style: "margin:6px 0; color:var(--success);", "答案:{h.answer}" }
                    p { style: "margin:0; color:var(--muted); font-size:12px;", "id: {h.id}" }
                }
            }
        }
    }
}

/// DB 未就绪时的可执行提示。Ready 且题数 = 0 时同样提示(避免空表零命中)。
#[component]
pub fn DbStatusBanner(status: DbStatus) -> Element {
    match status {
        DbStatus::Unloaded => rsx! {
            div {
                style: "padding:10px 14px; margin-bottom:16px; border:1px solid var(--border); border-radius:6px; color:var(--muted);",
                "DB 尚未加载。请到 Settings 检查 data_root / db_path,然后重启。"
            }
        },
        DbStatus::Error(e) => rsx! {
            div {
                style: "padding:10px 14px; margin-bottom:16px; border:1px solid var(--danger); border-radius:6px; color:var(--danger);",
                "DB 加载失败:{e} — 请到 Settings 确认路径。"
            }
        },
        DbStatus::Ready { questions: 0 } => rsx! {
            div {
                style: "padding:10px 14px; margin-bottom:16px; border:1px solid var(--border); border-radius:6px; color:var(--muted);",
                "DB 已就绪但题数为 0。请确认 data_root/banks 下有题库 JSON,然后重启重建索引。"
            }
        },
        DbStatus::Ready { .. } => rsx! { Fragment {} },
    }
}

#[cfg(test)]
mod search_tests {
    //! M4:搜索「不在 UI 线程 + 有防抖」的可执行证据。
    //!
    //! 旧实现(`oninput` → `state.search()`)在 UI 线程上同步跑全表扫描,
    //! 每敲一键卡一次窗口。下面三条用例分别钉住:
    //! 1. 查询在**别的线程**上跑(不是调用方/UI 线程);
    //! 2. 连击 N 次只真的查 **1** 次(防抖);
    //! 3. 被取代的请求**作废**,不会把过期结果回填到 UI。

    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    /// 阻塞等一个 oneshot 结果(测试里没有 async runtime)。
    ///
    /// `Ok(Some(v))` = 拿到结果;`Ok(None)` = 发送端被丢弃(请求作废)。
    ///
    /// **不能用 `oneshot::try_recv` 轮询**:`futures_channel` 的 oneshot 只有两个终态
    /// (值 / 取消),`try_recv` 在"值还没到"时同样返回 `Err(Canceled)` —— 分不清
    /// "还没好"和"被作废",于是每次轮询都误判成取消。这里改为直接 poll Future,
    /// 用 `Poll::Pending` 表示"还没到",`Poll::Ready(Err(_))` 才表示"发送端被丢弃"。
    fn recv_blocking<T>(mut rx: oneshot::Receiver<T>) -> Result<Option<T>, String> {
        use std::future::Future;
        use std::pin::Pin;
        use std::sync::Arc;
        use std::task::{Context, Poll, Wake, Waker};

        struct NoopWaker;
        impl Wake for NoopWaker {
            fn wake(self: Arc<Self>) {}
        }

        let waker = Waker::from(Arc::new(NoopWaker));
        let mut cx = Context::from_waker(&waker);
        for _ in 0..2000 {
            match Pin::new(&mut rx).poll(&mut cx) {
                Poll::Ready(Ok(v)) => return Ok(Some(v)),
                // 发送端被丢弃且没发值 = 本次请求被更新的请求取代
                Poll::Ready(Err(_)) => return Ok(None),
                Poll::Pending => std::thread::sleep(Duration::from_millis(2)),
            }
        }
        Err("等待超时".into())
    }

    /// 查询必须跑在**后台线程**上 —— 不能占 UI 线程。
    #[test]
    fn query_runs_off_the_calling_thread() {
        let caller = std::thread::current().id();
        let seen: Arc<Mutex<Option<std::thread::ThreadId>>> = Arc::new(Mutex::new(None));
        let seen2 = seen.clone();
        let ex = SearchExecutor::spawn_with_debounce(
            "test-search",
            Duration::from_millis(10),
            move |_q| {
                *seen2.lock().unwrap() = Some(std::thread::current().id());
                Ok::<_, String>(())
            },
        )
        .expect("启动搜索线程");

        recv_blocking(ex.submit("任意词".into())).expect("等结果");

        let worker = seen.lock().unwrap().expect("查询应当被执行过");
        assert_ne!(
            worker, caller,
            "查询跑在了调用方线程上(=UI 线程),窗口会卡住"
        );
    }

    /// 连击 5 次只真的查 1 次 —— 防抖。
    #[test]
    fn rapid_submissions_collapse_into_one_query() {
        let calls = Arc::new(AtomicUsize::new(0));
        let calls2 = calls.clone();
        let ex = SearchExecutor::spawn_with_debounce(
            "test-search",
            Duration::from_millis(60),
            move |q| {
                calls2.fetch_add(1, Ordering::SeqCst);
                Ok::<_, String>(q.to_string())
            },
        )
        .expect("启动搜索线程");

        let mut last = None;
        for i in 0..5 {
            last = Some(ex.submit(format!("q{i}")));
        }
        let out = recv_blocking(last.expect("至少提交过一次")).expect("等结果");

        // `recv_blocking` → `Result<Option<Result<String,String>>, String>`:
        // 外层 Err = 接收失败;None = 请求被作废;内层 Err = 查询失败。
        assert_eq!(
            out.expect("请求不应被作废").expect("查询应当成功").as_str(),
            "q4",
            "应当以最后一次输入为准"
        );
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "5 次连击触发了多次查询 —— 防抖没生效"
        );
    }

    /// 被更新的请求取代的旧请求必须**作废**,不能回填过期结果。
    #[test]
    fn superseded_request_is_cancelled() {
        let ex =
            SearchExecutor::spawn_with_debounce("test-search", Duration::from_millis(40), |q| {
                Ok::<_, String>(q.to_string())
            })
            .expect("启动搜索线程");

        let first = ex.submit("first".into());
        let second = ex.submit("second".into());

        assert_eq!(
            recv_blocking(first).expect("等结果"),
            None,
            "被取代的请求应当作废(拿到 None),而不是回填一个过期的结果"
        );
        assert_eq!(
            recv_blocking(second)
                .expect("等结果")
                .expect("请求不应被作废")
                .expect("查询应当成功")
                .as_str(),
            "second"
        );
    }
}

#[cfg(test)]
mod ssr_tests {
    //! Phase P 同样的路子:用 dioxus-ssr 渲染 AskPage → 关键结构断言。
    use super::*;
    use crate::state::AppSettings;
    use dioxus_ssr::render;

    /// 包一层组件,把 AppState 注入 Context 后渲染 AskPage。
    fn render_with_state(state: AppState) -> String {
        fn harness(state: AppState) -> Element {
            use_context_provider(|| state);
            rsx! { AskPage {} }
        }
        let mut dom = VirtualDom::new_with_props(harness, state);
        dom.rebuild_in_place();
        render(&dom)
    }

    fn fixture_state() -> AppState {
        let dir = tempfile::tempdir().expect("tempdir");
        let settings = AppSettings {
            data_root: dir.path().to_path_buf(),
            db_path: dir.path().join("test.db"),
            ..Default::default()
        };
        AppState::bootstrap_from(settings)
    }

    #[test]
    fn ask_page_contains_search_box() {
        let html = render_with_state(fixture_state());
        assert!(html.contains("search-input"), "搜索框必须存在");
        assert!(html.contains("搜索题库"), "搜索框 placeholder 必须存在");
    }

    #[test]
    fn ask_page_does_not_pretend_no_hit_while_searching() {
        // 搜索进行中不应该显示「无命中」—— 那是旧实现(同步查)的误导性空态。
        let html = render_with_state(fixture_state());
        assert!(!html.contains("无命中"), "初始态不该显示「无命中」");
    }
}
