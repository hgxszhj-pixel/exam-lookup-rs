//! AskPage:关键词查题 + 命中预览。
//!
//! **这一页现在只是 [`SearchPage`](crate::ui::common::SearchPage) 的薄包装**
//! (R-051 / U2):输入框、防抖、后台搜索、代际号丢弃过期结果、空态文案、
//! 命中卡片外壳全部住在共享实现里,这里只说明「查什么」和「命中长什么样」。
//!
//! 搜索跑在后台线程,而且带防抖(M4)—— 细节见 [`SearchPage`]。
//! 数字键 1-9 跳转靠按钮组(避免 wasm-bindgen 跨 desktop 依赖)。

use crate::ui::common::{SearchPage, SearchPageSpec, SearchTarget};
use dioxus::prelude::*;

/// 一次查询返回的题库命中条数上限。
const ASK_HIT_LIMIT: usize = 16;

/// Ask 页的搜索页规格 —— 与 cards 页的全部差异都在这里。
fn search_spec() -> SearchPageSpec {
    SearchPageSpec {
        placeholder: "搜索题库(支持中英文,按 / 聚焦)".to_string(),
        // Ask 页历史上没有页面标题(h1)—— 保持不变。
        heading: None,
        // Ask 页历史上没有「在搜索框输入关键词」这条空态提示 —— 保持不变。
        empty_hint: None,
        // Ask 页**不浏览**:空查询就空着(保持原样)。
        browse_limit: None,
        browse_hint: None,
        thread_name: "ask-search".to_string(),
        target: SearchTarget::Questions {
            limit: ASK_HIT_LIMIT,
        },
    }
}

#[component]
pub fn AskPage() -> Element {
    rsx! {
        SearchPage { spec: search_spec() }
    }
}

#[cfg(test)]
mod ssr_tests {
    //! Phase P 同样的路子:用 dioxus-ssr 渲染 AskPage → 关键结构断言。
    use super::*;
    use crate::ui::test_support::{fixture_state, render_page};

    /// Ask 页入口 —— 必须是**无捕获**的 `fn() -> Element`
    /// (Dioxus 0.7 的 `VirtualDom::new_with_props` 只接这样的 fn pointer)。
    fn page() -> Element {
        rsx! { AskPage {} }
    }

    #[test]
    fn ask_page_contains_search_box() {
        let html = render_page(page, fixture_state());
        assert!(html.contains("search-input"), "搜索框必须存在");
        assert!(html.contains("搜索题库"), "搜索框 placeholder 必须存在");
    }

    #[test]
    fn ask_page_does_not_pretend_no_hit_while_searching() {
        // 搜索进行中不应该显示「无命中」—— 那是旧实现(同步查)的误导性空态。
        let html = render_page(page, fixture_state());
        assert!(!html.contains("无命中"), "初始态不该显示「无命中」");
    }

    #[test]
    fn ask_page_has_no_heading_and_no_empty_hint() {
        // Ask 页与 Cards 页的差异必须保持:Ask 没有 h1,也没有「在搜索框输入关键词」。
        let html = render_page(page, fixture_state());
        assert!(!html.contains("背题卡片"), "Ask 页不该出现 Cards 页的标题");
        assert!(
            !html.contains("在搜索框输入关键词"),
            "Ask 页不该出现 Cards 页的空态提示"
        );
    }
}
