//! CardsPage:背题卡片(Phase G — 接 `card` / `card_fts`)。
//!
//! 数据源:`data_root/crawl/*问答.json` → IndexBuilder → SQLite `card` + `card_fts`。
//! 搜索:`state.search_cards(query, limit)` → `Vec<CardHit>`。
//!
//! **这一页现在只是 [`SearchPage`](crate::ui::common::SearchPage) 的薄包装**
//! (R-051 / U2):与 Ask 页共享输入框、防抖、后台搜索、代际号、空态文案与
//! 命中卡片外壳,这里只说明「查什么」和「命中长什么样」。
//!
//! 搜索跑在后台线程,而且带防抖(M4)—— 与 Ask 页同一套
//! [`SearchExecutor`](crate::ui::common::SearchExecutor)。

use crate::ui::common::{SearchPage, SearchPageSpec, SearchTarget};
use dioxus::prelude::*;

/// 浏览模式默认列出的卡片数。
///
/// 此前这个页面**一进来是空的** —— 卡片只在用户输入关键词后才出现
/// (用户反馈:「界面怎么没有题目」)。现在默认列出前 N 张,搜索框变成**筛选**。
const CARD_BROWSE_LIMIT: usize = 32;

/// 一次查询返回的问答材料命中条数上限。
const CARDS_HIT_LIMIT: usize = 32;

/// Cards 页的搜索页规格 —— 与 Ask 页的全部差异都在这里。
fn search_spec() -> SearchPageSpec {
    SearchPageSpec {
        placeholder: "搜索问答材料(crawl/*问答.json,按 / 聚焦)".to_string(),
        heading: Some("背题卡片".to_string()),
        empty_hint: Some("在搜索框输入关键词,匹配 card.title + card.body。".to_string()),
        // **浏览模式**:进页面先列前 32 张,搜索框变成筛选(用户反馈「界面怎么没有题目」)。
        browse_limit: Some(CARD_BROWSE_LIMIT),
        browse_hint: Some(format!(
            "默认列出前 {CARD_BROWSE_LIMIT} 张;输入关键词可搜索全部卡片。"
        )),
        thread_name: "cards-search".to_string(),
        target: SearchTarget::Cards { limit: CARDS_HIT_LIMIT },
    }
}

#[component]
pub fn CardsPage() -> Element {
    rsx! {
        SearchPage { spec: search_spec() }
    }
}

#[cfg(test)]
mod ssr_tests {
    //! 用 dioxus-ssr 渲染 CardsPage → 关键结构断言。
    use super::*;
    use crate::ui::test_support::{fixture_state, fixture_state_with_cards, render_page};

    /// Cards 页入口 —— 必须是**无捕获**的 `fn() -> Element`
    /// (Dioxus 0.7 的 `VirtualDom::new_with_props` 只接这样的 fn pointer)。
    fn page() -> Element {
        rsx! { CardsPage {} }
    }

    #[test]
    fn cards_page_contains_search_box_and_hint() {
        let html = render_page(page, fixture_state());
        assert!(html.contains("背题卡片"), "页面标题必须存在");
        assert!(html.contains("search-input"), "搜索框必须存在");
        assert!(html.contains("在搜索框输入关键词"), "空态提示必须存在");
    }

    /// **浏览模式**:进页面就该看到卡片,而不是一片空白。
    ///
    /// 用户反馈「界面怎么没有题目」—— 卡片此前只在输入关键词后才出现。
    /// 这个用例钉住「空查询也能列出卡片」,并顺带钉住浏览态的提示文案。
    #[test]
    fn cards_page_lists_cards_without_any_query() {
        let html = render_page(page, fixture_state_with_cards());
        assert!(
            html.contains("什么是网络安全?"),
            "空查询时也应该列出卡片(浏览模式): {html}"
        );
        assert!(
            html.contains("默认列出前"),
            "浏览模式应给出提示: {html}"
        );
        // 浏览出来的行没有「匹配方式」这回事 —— 那个角标只在**搜索**时显示。
        assert!(
            !html.contains(">Like<"),
            "浏览模式不该显示命中方式角标: {html}"
        );
    }

    #[test]
    fn cards_page_keeps_its_own_placeholder() {
        // Ask 页与 Cards 页的 placeholder 必须各自保持 —— 共享实现不该把它们抹平。
        let html = render_page(page, fixture_state());
        assert!(
            html.contains("搜索问答材料"),
            "Cards 页的 placeholder 必须存在: {html}"
        );
        assert!(
            !html.contains("搜索题库"),
            "Cards 页不该出现 Ask 页的 placeholder"
        );
    }
}
