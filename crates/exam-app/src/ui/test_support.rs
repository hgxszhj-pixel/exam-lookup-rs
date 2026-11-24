//! 共享测试支撑 —— `fixture_state` / 渲染助手**只此一份**(R-051 / U2)。
//!
//! 以前 ask / cards / practice / settings 四个测试模块**各抄了一份**
//! `fixture_state` + `render_with_state`。抄一份就要改一份,四份很快就会走样;
//! 更糟的是「抄错了也没人发现」—— 四份都能跑通,于是错的那份也是绿的。
//!
//! 现在这里是**唯一**一份;`ui/dedup_guard.rs` 的用例盯着「别再抄回去」。

use crate::state::{AppSettings, AppState};
use dioxus::prelude::*;
use dioxus_ssr::render;

/// 造一个指向**空临时目录**的 AppState(DB 未就绪 → 横幅会提示去 Settings)。
pub(crate) fn fixture_state() -> AppState {
    fixture_with(|s| s)
}

/// 造一个指向空临时目录、且 `auto_rebuild` 指定的 AppState。
pub(crate) fn fixture_state_with_auto_rebuild(auto_rebuild: bool) -> AppState {
    fixture_with(|s| AppSettings { auto_rebuild, ..s })
}

/// 造一个指向空临时目录的 AppState;`settings` 交给 `tweak` 微调。
fn fixture_with(tweak: impl FnOnce(AppSettings) -> AppSettings) -> AppState {
    let dir = tempfile::tempdir().expect("tempdir");
    let settings = tweak(AppSettings {
        data_root: dir.path().to_path_buf(),
        db_path: dir.path().join("test.db"),
        ..Default::default()
    });
    AppState::bootstrap_from(settings)
}

/// 渲染一个页面组件(把 AppState 注入 Context)→ HTML 字符串。
///
/// `page` 必须是**无捕获**的 `fn() -> Element` —— Dioxus 0.7 的
/// `VirtualDom::new_with_props` 只接这样的 fn pointer(带捕获的闭包不行)。
/// 所以每个页面在自己的测试模块里给一个三行的入口函数就行,其余机制都在这里。
///
/// 页面与 AppState 一起当 props 传(元组),是为了让 harness 本身保持无捕获:
/// harness 只能是 `fn((AppState, fn() -> Element)) -> Element`。
pub(crate) fn render_page(page: fn() -> Element, state: AppState) -> String {
    fn harness(props: (AppState, fn() -> Element)) -> Element {
        let (state, page) = props;
        use_context_provider(|| state);
        rsx! { {page()} }
    }
    let mut dom = VirtualDom::new_with_props(harness, (state, page));
    dom.rebuild_in_place();
    render(&dom)
}
