//! 「点按钮 → 后台线程干活 → 结果回到 UI 线程」这一段的**可测内核**。
//!
//! ## 为什么要有这个模块
//!
//! GUI 的 `onclick` 回调里要起后台线程(重建索引是 IO 密集的:读全部题库 JSON +
//! 写 SQLite)。旧实现直接在 `onclick` 里同步重建,后果是:
//!
//! 1. 窗口全程无响应(拿不到事件、不重绘);
//! 2. `rebuilding.set(true)` 与 `set(false)` 在同一个同步回调里,中间没有让出点
//!    → 「重建中…」永远渲染不出来。
//!
//! 修法是把重建搬到后台 OS 线程,用 `oneshot` 把结果送回 UI 线程再更新 signal。
//!
//! **但这段逻辑没法测** —— SSR(`dioxus-ssr`)只渲染 HTML,**不派发 DOM 事件**,
//! 所以「点一下按钮会不会真的起线程、结果回不回来」一直没有测试盯着。
//!
//! 把「起线程 → 干活 → 送回结果」抽成 [`run_in_background`] 之后,下面三条
//! 性质就有测试了:
//!
//! - **工作跑在另一个线程上**(不能在 UI 线程同步做 —— 窗口会无响应);
//! - **结果原样回来**;
//! - **两条兜底路径**:线程起不来、线程 panic 了。
//!
//! 兜底这两条尤其重要:它们对应的是「UI 永远卡在『重建中…』」的界面死锁。

use futures_channel::oneshot;
use std::thread;

/// 后台任务的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackgroundResult {
    /// 线程正常跑完 —— `String` 是它产出的话。
    Done(String),
    /// 线程**没能启动**(名字非法 / 系统拒绝)。
    ///
    /// UI 必须有兜底:不能把界面永远卡在「进行中」。
    SpawnFailed(String),
    /// 线程启动了,但**没能把结果送回来**(`work` panic 了,或线程被 kill)。
    Lost,
}

/// 在**后台 OS 线程**上跑 `work`,把它的结果送回调用方。
///
/// 返回的 future **await 到的就是后台线程的结果** —— UI 侧在
/// `dioxus::prelude::spawn` 里 await 它,然后在 **UI 线程**上更新 signal
/// (signal 只能在 UI 线程写,否则不会触发重渲染)。
///
/// `work` 在后台线程上跑,所以它必须 `Send + 'static`,而且**不能**去碰
/// 非 `Send` 的东西(`rusqlite::Connection` 就是 `!Send`)。
///
/// # 例子
///
/// ```ignore
/// dioxus::prelude::spawn(async move {
///     let msg = match background::run_in_background("manual-rebuild", move || {
///         match state.rebuild_index(&root, &dbp) {
///             Ok(stats) => format!("重建完成:{}/{} 题", stats.banks, stats.questions),
///             Err(e) => e.to_string(),
///         }
///     })
///     .await
///     {
///         BackgroundResult::Done(msg) => msg,
///         BackgroundResult::SpawnFailed(e) => format!("重建线程启动失败:{e}"),
///         BackgroundResult::Lost => "重建线程异常退出".to_string(),
///     };
///     rebuild_msg.set(Some(msg));
///     rebuilding.set(false);
/// });
/// ```
pub async fn run_in_background<F>(thread_name: &str, work: F) -> BackgroundResult
where
    F: FnOnce() -> String + Send + 'static,
{
    // `std::thread::Builder::name` 对**含内部 NUL 的名字是 panic,不是报错**
    // (实测:panic 在 `std::thread::Builder::name` 里,连 spawn 都没走到)。
    // 所以这里**先自己查一遍**,把它变成一条正常的失败路径 ——
    // 这个函数必须**永不 panic**:它跑在 UI 的事件回调里,panic 会把界面卡死。
    if thread_name.contains('\0') {
        return BackgroundResult::SpawnFailed(format!("线程名非法(含 NUL 字符):{thread_name:?}"));
    }
    let (tx, rx) = oneshot::channel::<String>();
    match thread::Builder::new()
        .name(thread_name.to_string())
        .spawn(move || {
            // `work` panic 的**后果**由下面 `rx.await` 的 `Err` 分支接住 ——
            // 这里不能让它把整个进程带走(后台线程 panic 默认不会,进程照常跑)。
            let _ = tx.send(work());
        }) {
        Ok(_) => match rx.await {
            Ok(msg) => BackgroundResult::Done(msg),
            // 发送端被 drop ⇒ `work` panic 了(或线程被 kill)。
            Err(_) => BackgroundResult::Lost,
        },
        Err(e) => BackgroundResult::SpawnFailed(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// 在测试里把 future 跑完。
    ///
    /// `futures-executor` 只在 dev-dependencies 里 —— 它是**测试专用**的
    /// 执行器,生产代码用的是 Dioxus 自己的运行时。
    fn block_on<F: std::future::Future>(fut: F) -> F::Output {
        futures_executor::block_on(fut)
    }

    /// **核心不变量(P1-4)**:工作必须跑在**另一个**线程上。
    ///
    /// 旧实现直接在 UI 线程同步重建 → 窗口全程无响应(拿不到事件、不重绘)。
    /// 这条断言把那个性质钉住:谁把 `work` 挪回调用线程,谁就会红。
    #[test]
    fn work_runs_on_another_thread() {
        let caller = thread::current().id();
        let seen: Arc<Mutex<Option<thread::ThreadId>>> = Arc::new(Mutex::new(None));
        let seen_bg = seen.clone();

        let out = block_on(run_in_background("bg-thread", move || {
            *seen_bg.lock().unwrap() = Some(thread::current().id());
            "ok".to_string()
        }));

        assert_eq!(out, BackgroundResult::Done("ok".to_string()));
        let worker = seen.lock().unwrap().expect("工作应该跑过了");
        assert_ne!(
            worker, caller,
            "工作跑在了调用线程上 —— UI 线程会同步阻塞(窗口无响应)"
        );
    }

    /// 结果必须**原样**回来 —— 通道不能吞内容、不能改内容。
    #[test]
    fn result_is_returned_verbatim() {
        let payload = "重建完成:banks=2 questions=1760 cards=0 errors=0";
        let out = block_on(run_in_background("bg-thread", move || payload.to_string()));
        assert_eq!(out, BackgroundResult::Done(payload.to_string()));
    }

    /// `work` panic 了 → 结果送不回来 → 必须报 [`BackgroundResult::Lost`],
    /// 而不是永远挂着(UI 卡在「重建中…」)。
    ///
    /// 注意:后台线程 panic **不会**带走整个进程(默认策略),所以这里能拿到结果。
    #[test]
    fn a_panicking_worker_is_reported_as_lost() {
        let out = block_on(run_in_background("bg-thread", move || {
            panic!("boom");
        }));
        assert_eq!(out, BackgroundResult::Lost);
    }

    /// 线程**起不来** → 必须报 [`BackgroundResult::SpawnFailed`],而不是 panic。
    ///
    /// 线程名里带 NUL 是 `std::thread::Builder` 明确拒绝的(名字必须不含内部 NUL)。
    /// 实测:直接把它交给 `Builder::name` 会**在 `name()` 里 panic**,连 spawn 都
    /// 走不到 —— 所以 [`run_in_background`] 自己先查一遍,把它变成一条正常的失败路径。
    /// 这条测试同时钉住「这个函数永不 panic」(它跑在 UI 的事件回调里)。
    #[test]
    fn an_unstartable_thread_is_reported_as_spawn_failed() {
        let out = block_on(run_in_background("bad\0name", move || "never".to_string()));
        match out {
            BackgroundResult::SpawnFailed(msg) => {
                assert!(!msg.is_empty(), "失败原因不能是空串 —— UI 要显示给人看");
            }
            other => panic!("线程起不来时应当报 SpawnFailed,实际是 {other:?}"),
        }
    }
}
