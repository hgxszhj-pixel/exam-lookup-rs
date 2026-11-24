//! CardsPage:背题卡片(Phase G — 接 `card` / `card_fts`)。
//!
//! 数据源:`data_root/crawl/*问答.json` → IndexBuilder → SQLite `card` + `card_fts`。
//! 搜索:`state.search_cards(query, limit)` → `Vec<CardHit>`。
//!
//! **搜索跑在后台线程,而且带防抖**(M4)—— 与 `ui/ask.rs` 同一套
//! [`SearchExecutor`]。旧实现在 `oninput` 里同步查,每敲一键卡一次窗口。

use crate::state::AppState;
use crate::ui::common::{DbStatusBanner, SearchExecutor};
use dioxus::prelude::*;
use exam_engine::{CardHit, MatchKind};
use rusqlite::Connection;

/// 浏览模式默认列出的卡片数。
///
/// 此前这个页面**一进来是空的** —— 卡片只在用户输入关键词后才出现
/// (用户反馈:「界面怎么没有题目」)。现在默认列出前 N 张,搜索框变成**筛选**。
const CARD_BROWSE_LIMIT: usize = 32;

/// 取前 N 张卡片(**浏览模式**:要的是「有什么」,不是「匹配什么」)。
///
/// 直接查 `card` 表,不走 FTS —— FTS 需要查询词,浏览时没有查询词。
fn load_card_batch(conn: &Connection, limit: usize) -> Result<Vec<CardHit>, String> {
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
                // 浏览模式没有「匹配方式」;UI 上这一栏只在**搜索**时才显示。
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

#[component]
pub fn CardsPage() -> Element {
    let state = use_context::<AppState>();
    let mut query = use_signal(String::new);
    let mut hits: Signal<Vec<exam_engine::CardHit>> = use_signal(Vec::new);
    let mut error = use_signal(|| Option::<String>::None);
    // 搜索中(请求已发出,结果还没回来)。
    let mut searching = use_signal(|| false);
    // 代际号:每次输入 +1。回填结果前先比对,过期结果直接丢弃。
    let mut gen = use_signal(|| 0u64);
    // 后台搜索执行器(UI 线程创建,查询跑在后台线程)。
    let executor = use_hook(|| {
        let st = state.clone();
        SearchExecutor::spawn("cards-search", move |q| st.search_cards(q, 32))
            .map_err(|e| e.to_string())
    });

    // **浏览模式**:进页面先把前 N 张卡片列出来(以前是空的 —— 用户反馈「界面怎么没有题目」)。
    // `use_hook` 只在首次渲染跑一次;DB 还没建索引时留空,重建后重新进本页即可。
    let st_browse = state.clone();
    let browse: Vec<CardHit> = use_hook(move || {
        let st = st_browse;
        // 先把结果绑到局部变量:否则 `st.conn()` 返回的临时值会活到块尾,
        // 而 `st` 先被 drop ⇒ 借用报错。
        let guard = st.conn();
        let rows = match guard {
            Ok(g) => match g.as_ref() {
                Some(conn) => load_card_batch(conn, CARD_BROWSE_LIMIT).unwrap_or_default(),
                None => Vec::new(),
            },
            Err(_) => Vec::new(),
        };
        rows
    });

    // 当前该显示什么:空查询 ⇒ 浏览列表;有查询 ⇒ 搜索结果。
    let shown: Vec<CardHit> = if query.read().trim().is_empty() {
        browse.clone()
    } else {
        hits.read().clone()
    };

    rsx! {
        main {
            id: "main",
            style: "max-width:880px; margin:0 auto; padding:24px 16px;",
            DbStatusBanner { status: state.db_status_snapshot() }
            h1 { "背题卡片" }
            div {
                style: "display:flex; align-items:center; gap:8px; margin-bottom:16px;",
                input {
                    r#type: "search",
                    id: "search-input",
                    placeholder: "搜索问答材料(crawl/*问答.json,按 / 聚焦)",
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
                                    // 结果回到 **UI 线程** 再写 signal —— signal 只能在 UI 线程写。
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
            if query.read().trim().is_empty() && browse.is_empty() {
                p { style: "color:var(--muted);", "在搜索框输入关键词,匹配 card.title + card.body。" }
            }
            if query.read().trim().is_empty() && !browse.is_empty() {
                p { style: "color:var(--muted); font-size:12px;",
                    "默认列出前 {CARD_BROWSE_LIMIT} 张;输入关键词可搜索全部卡片。" }
            }
            for (i, h) in shown.iter().enumerate() {
                div {
                    key: "{h.id}",
                    style: "border:1px solid var(--border); border-radius:8px; padding:12px; margin:8px 0; background:var(--card);",
                    div {
                        style: "color:var(--muted); font-size:12px; margin-bottom:4px;",
                        "{i+1}. "
                        if !query.read().trim().is_empty() {
                            span {
                                style: "margin-right:8px; padding:2px 6px; border-radius:4px; background:var(--code-bg);",
                                "{h.match_kind:?}"
                            }
                        }
                        span { "{h.src}" }
                        span { style: "float:right;", "score {h.score:.3}" }
                    }
                    p { style: "margin:6px 0; font-weight:600;", "{h.title}" }
                    p { style: "margin:6px 0;", "{h.body}" }
                    if let Some(note) = h.source_note.as_ref() {
                        p { style: "margin:6px 0; color:var(--muted); font-size:12px;",
                            "来源:{note}" }
                    }
                    p { style: "margin:0; color:var(--muted); font-size:12px;", "id: {h.id}" }
                }
            }
        }
    }
}

#[cfg(test)]
mod ssr_tests {
    //! 用 dioxus-ssr 渲染 CardsPage → 关键结构断言。
    use super::*;
    use crate::state::AppSettings;
    use dioxus_ssr::render;

    fn render_with_state(state: AppState) -> String {
        fn harness(state: AppState) -> Element {
            use_context_provider(|| state);
            rsx! { CardsPage {} }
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
    fn cards_page_contains_search_box_and_hint() {
        let html = render_with_state(fixture_state());
        assert!(html.contains("背题卡片"), "页面标题必须存在");
        assert!(html.contains("search-input"), "搜索框必须存在");
        assert!(html.contains("在搜索框输入关键词"), "空态提示必须存在");
    }
}
