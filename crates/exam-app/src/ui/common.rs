//! 页面之间共用的 UI 组件与工具(与具体页面无关的东西住这里)。
//!
//! **为什么有这一个模块**:`SearchExecutor`(防抖 + 后台执行)和 DB 状态指示器
//! 原先住在 `ui/ask.rs` 里,于是 `ui/cards.rs` 不得不
//! `use crate::ui::ask::{...}` —— 一个页面模块去够兄弟页面的私货。
//! Standards 轴的 "Feature Envy" 指的就是这个。搬到中立模块后,两个页面都从
//! 同一个地方取。
//!
//! **R-051(U2)**:这里还住着「搜索页」的共享实现 —— ask 页与 cards 页以前是
//! 两份几乎一样的代码(81% 重复),现在两页都是 [`SearchPage`] 的薄包装:
//! 输入框、防抖、后台搜索、代际号丢弃过期结果、空态文案、命中卡片外壳
//! **只写一份**;两页真正不同的只有「查什么」([`SearchPageSpec::run`])和
//! 「命中正文长什么样」([`HitBody`])。

use std::sync::mpsc;
use std::time::Duration;

use dioxus::prelude::*;
use futures_channel::oneshot;

use crate::state::{AppState, DbStatus};
use exam_engine::{CardHit, MatchKind, SearchHit};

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

/// 一条命中结果的**统一视图**。
///
/// ask 页的命中是题库题(`SearchHit`:题干 + 答案),cards 页的命中是问答材料
/// (`CardHit`:标题 + 正文 + 来源说明)。两者的**外壳**(序号 / 命中方式 / 来源 /
/// 分数)完全一样,只有正文不同 —— 于是正文被收敛成 [`HitBody`] 这个枚举,
/// 共享的页面组件就不必泛型化。
#[derive(Debug, Clone, PartialEq)]
pub struct HitView {
    /// 命中 id(同时用作卡片 key 与页面底部的 "id: …")。
    pub id: String,
    /// 来源标识(题库名 / 卡片文件名)。
    pub src: String,
    /// 相关度分数。
    pub score: f64,
    /// 命中方式(FTS 命中 / LIKE 兜底)。
    pub match_kind: MatchKind,
    /// 命中正文。
    pub body: HitBody,
}

/// 命中正文的两种形态 —— 共享组件里**唯一**按结果类型分叉的地方。
#[derive(Debug, Clone, PartialEq)]
pub enum HitBody {
    /// 题库命中:题干 + 答案。
    Question {
        /// 题干。
        question: String,
        /// 答案。
        answer: String,
    },
    /// 问答材料命中:标题 + 正文(+ 可选的来源说明)。
    Card {
        /// 卡片标题。
        title: String,
        /// 卡片正文。
        body: String,
        /// 来源说明(crawl JSON 的 `_src`)。
        source_note: Option<String>,
    },
}

impl From<SearchHit> for HitView {
    fn from(h: SearchHit) -> Self {
        Self {
            id: h.id,
            src: h.src,
            score: h.score,
            match_kind: h.match_kind,
            body: HitBody::Question {
                question: h.question,
                answer: h.answer,
            },
        }
    }
}

impl From<CardHit> for HitView {
    fn from(h: CardHit) -> Self {
        Self {
            id: h.id,
            src: h.src,
            score: h.score,
            match_kind: h.match_kind,
            body: HitBody::Card {
                title: h.title,
                body: h.body,
                source_note: h.source_note,
            },
        }
    }
}

/// 搜索页的规格 —— 抽出共享实现之后,每个页面要说明的**全部**差异。
#[derive(Clone, PartialEq)]
pub struct SearchPageSpec {
    /// 搜索框 placeholder。
    pub placeholder: String,
    /// 页面标题(`h1`);`None` = 不显示标题。
    pub heading: Option<String>,
    /// 额外的空态提示;`None` = 不显示。
    pub empty_hint: Option<String>,
    /// **浏览模式**:查询词为空时先列前 N 条;`None` = 不浏览(空查询就空着)。
    pub browse_limit: Option<usize>,
    /// 浏览模式下的提示文案(例如「默认列出前 32 张」);`None` = 不显示。
    pub browse_hint: Option<String>,
    /// 后台搜索线程名(诊断用)。
    pub thread_name: String,
    /// 查什么(题库 / 问答材料)以及查多少条。
    pub target: SearchTarget,
}

/// 搜索目标 —— 两页真正不同的「查什么」。
///
/// 做成**数据**而不是函数指针,是为了让规格能被诚实地比较
/// (`PartialEq` 派生的 compare)—— 函数指针比较在 Rust 里是「不可预测」的
/// (`unpredictable_function_pointer_comparisons`),拿它做 memoization 的
/// 依据不靠谱。
#[derive(Clone, Copy, PartialEq)]
pub enum SearchTarget {
    /// 题库题(`q` / `q_fts`),命中上限由页面给出。
    Questions {
        /// 最多返回多少条命中。
        limit: usize,
    },
    /// 问答材料(`card` / `card_fts`),命中上限由页面给出。
    Cards {
        /// 最多返回多少条命中。
        limit: usize,
    },
}

/// 一条命中的正文(ask: 题干 + 答案;cards: 标题 + 正文 + 来源说明)。
fn hit_body(body: &HitBody) -> Element {
    match body {
        HitBody::Question { question, answer } => rsx! {
            p { style: "margin:6px 0;", "{question}" }
            p { style: "margin:6px 0; color:var(--success);", "答案:{answer}" }
        },
        HitBody::Card {
            title,
            body,
            source_note,
        } => rsx! {
            p { style: "margin:6px 0; font-weight:600;", "{title}" }
            p { style: "margin:6px 0;", "{body}" }
            if let Some(note) = source_note {
                p { style: "margin:6px 0; color:var(--muted); font-size:12px;",
                    "来源:{note}" }
            }
        },
    }
}

/// 搜索页的共享实现(ask / cards 两页共用)。
///
/// **搜索跑在后台线程,而且带防抖**(M4)。
///
/// 旧实现:`oninput` 直接调 `state.search(...)` —— 那是 **UI 线程**上的同步调用,
/// 而搜索的 LIKE 兜底是 `q.nq LIKE '%…%'`(全表扫描,题库 ~1768 行)。
/// 中文输入法**组字期间每敲一个字都会触发一次 `oninput`**,于是每敲一键就卡一次窗口。
/// 附带伤害:`state.search()` 全程持着 DB 锁,watcher 的索引重建也被搜索堵住。
///
/// 现在:输入 → [`SearchExecutor`](后台 OS 线程 + 防抖)→ 结果经 oneshot 回 UI 线程。
///
/// 数字键 1-9 跳转靠按钮组(避免 wasm-bindgen 跨 desktop 依赖)。
#[component]
pub fn SearchPage(spec: SearchPageSpec) -> Element {
    let state = use_context::<AppState>();
    let SearchPageSpec {
        placeholder,
        heading,
        empty_hint,
        browse_limit,
        browse_hint,
        thread_name,
        target,
    } = spec;
    let mut query = use_signal(String::new);
    let mut hits: Signal<Vec<HitView>> = use_signal(Vec::new);
    let mut error = use_signal(|| Option::<String>::None);
    // 搜索中(请求已发出,结果还没回来)。
    let mut searching = use_signal(|| false);
    // 代际号:每次输入 +1。回填结果前先比对,过期结果直接丢弃。
    let mut gen = use_signal(|| 0u64);
    // 后台搜索执行器(UI 线程创建,查询跑在后台线程)。
    let executor = use_hook(|| {
        let st = state.clone();
        SearchExecutor::spawn(&thread_name, move |q| match target {
            SearchTarget::Questions { limit } => st
                .search(q, None, limit)
                .map(|rows| rows.into_iter().map(HitView::from).collect()),
            SearchTarget::Cards { limit } => st
                .search_cards(q, limit)
                .map(|rows| rows.into_iter().map(HitView::from).collect()),
        })
        .map_err(|e| e.to_string())
    });

    // **浏览模式**:查询词为空时,先列前 N 条,而不是给用户一片空白。
    // `use_hook` 只在首帧跑一次 —— 重建索引后需重新进本页才刷新(见 R-060 的「已知限制」)。
    let browse: Vec<HitView> = use_hook(|| {
        let st = state.clone();
        match browse_limit {
            Some(n) => st
                .browse_cards(n)
                .unwrap_or_default()
                .into_iter()
                .map(HitView::from)
                .collect(),
            None => Vec::new(),
        }
    });
    // 当前该显示什么:空查询 ⇒ 浏览列表;有查询 ⇒ 搜索结果。
    let shown: Vec<HitView> = if query.read().trim().is_empty() {
        browse.clone()
    } else {
        hits.read().clone()
    };
    let browsing = query.read().trim().is_empty() && !browse.is_empty();

    rsx! {
        main {
            id: "main",
            style: "max-width:880px; margin:0 auto; padding:24px 16px;",
            DbStatusIndicator {
                status: state.db_status_snapshot(),
                variant: DbStatusVariant::Banner,
            }
            if let Some(title) = heading {
                h1 { "{title}" }
            }
            div {
                style: "display:flex; align-items:center; gap:8px; margin-bottom:16px;",
                input {
                    r#type: "search",
                    id: "search-input",
                    placeholder: "{placeholder}",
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
            if let Some(hint) = &empty_hint {
                if query.read().trim().is_empty() && shown.is_empty() {
                    p { style: "color:var(--muted);", "{hint}" }
                }
            }
            if browsing {
                if let Some(hint) = &browse_hint {
                    p { style: "color:var(--muted); font-size:12px;", "{hint}" }
                }
            }
            for (i, h) in shown.iter().enumerate() {
                div {
                    key: "{h.id}",
                    style: "border:1px solid var(--border); border-radius:8px; padding:12px; margin:8px 0; background:var(--card);",
                    div {
                        style: "color:var(--muted); font-size:12px; margin-bottom:4px;",
                        "{i+1}. "
                        if !browsing {
                            span {
                                style: "margin-right:8px; padding:2px 6px; border-radius:4px; background:var(--code-bg);",
                                "{h.match_kind:?}"
                            }
                        }
                        span { "{h.src}" }
                        span { style: "float:right;", "score {h.score:.3}" }
                    }
                    {hit_body(&h.body)}
                    p { style: "margin:0; color:var(--muted); font-size:12px;", "id: {h.id}" }
                }
            }
        }
    }
}

/// DB 状态的呈现变体。
#[derive(Clone, Copy, PartialEq)]
pub enum DbStatusVariant {
    /// 顶栏徽章:一行紧凑状态,**始终**显示。
    Badge,
    /// 页面横幅:只在「需要用户动手」时显示,并给出处理指引。
    Banner,
}

/// DB 状态指示器 —— 顶栏徽章与页面横幅的**唯一实现**。
///
/// 以前是两个近义组件:一个 match 一遍 `DbStatus` 出徽章,另一个再 match 一遍出横幅,
/// 于是「什么状态算健康」这条约定被抄了两份,改一处容易忘另一处。
/// 现在两处都走这一个组件,长相差异由 [`DbStatusVariant`] 显式表达。
#[component]
pub fn DbStatusIndicator(status: DbStatus, variant: DbStatusVariant) -> Element {
    match variant {
        DbStatusVariant::Badge => {
            let (color, text, title) = match &status {
                DbStatus::Unloaded => (
                    "var(--muted)",
                    "DB: 未加载".to_string(),
                    "尚未尝试加载".to_string(),
                ),
                DbStatus::Ready { questions } => (
                    "var(--success)",
                    format!("DB: 就绪 ({questions} 题)"),
                    format!("题数 {questions}"),
                ),
                DbStatus::Error(e) => ("var(--danger)", "DB: 错误".to_string(), e.clone()),
            };
            rsx! {
                span {
                    style: "color:{color}; font-size:12px; padding:2px 8px; border:1px solid {color}; border-radius:4px;",
                    title: "{title}",
                    "{text}"
                }
            }
        }
        DbStatusVariant::Banner => match &status {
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
        },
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
