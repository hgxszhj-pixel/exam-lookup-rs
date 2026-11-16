//! 页面之间共用的 UI 组件与工具(与具体页面无关的东西住这里)。
//!
//! **为什么有这一个模块**:`SearchExecutor`(防抖 + 后台执行)和 `DbStatusBanner`
//! (DB 状态横幅)原先住在 `ui/ask.rs` 里,于是 `ui/cards.rs` 不得不
//! `use crate::ui::ask::{...}` —— 一个页面模块去够兄弟页面的私货。
//! Standards 轴的 "Feature Envy" 指的就是这个。搬到中立模块后,两个页面都从
//! 同一个地方取。

use std::sync::mpsc;
use std::time::Duration;

use dioxus::prelude::*;
use futures_channel::oneshot;

use crate::state::DbStatus;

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
