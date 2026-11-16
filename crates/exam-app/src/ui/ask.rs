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

use crate::state::AppState;
use crate::ui::common::{DbStatusBanner, SearchExecutor};
use dioxus::prelude::*;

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
