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
    // 临时目录必须**活过整个测试** —— 它在 `AppState` 里被引用(错题本路径在它下面)。
    // 提前 drop 的话,写错题本的测试会**重建**那个目录(而且永远不清理)。
    let dir: &'static tempfile::TempDir =
        Box::leak(Box::new(tempfile::tempdir().expect("tempdir")));
    let settings = tweak(AppSettings {
        data_root: dir.path().to_path_buf(),
        db_path: dir.path().join("test.db"),
        // 错题本也指向临时目录 —— 默认位置在用户的应用数据目录里,不可重定向。
        wrong_book_path: Some(dir.path().join("wrong.json")),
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

/// 造一个**错题本文件损坏**的 AppState(损坏通知那条路径要用)。
///
/// 损坏的文件会被挪成 `.corrupt` 备份 —— 挪的是**这个临时目录里**的那份,
/// 不是用户的真实错题本。
pub(crate) fn fixture_state_with_corrupt_wrong_book() -> AppState {
    let dir: &'static tempfile::TempDir =
        Box::leak(Box::new(tempfile::tempdir().expect("tempdir")));
    let wb_path = dir.path().join("wrong.json");
    std::fs::write(&wb_path, b"{ not json").expect("write corrupt");
    let settings = AppSettings {
        data_root: dir.path().to_path_buf(),
        db_path: dir.path().join("test.db"),
        wrong_book_path: Some(wb_path),
        ..Default::default()
    };
    AppState::bootstrap_from(settings)
}

/// 造一个**索引里真有卡片**的 AppState(浏览模式要用)。
///
/// 写一个 `crawl/示例-问答.json` 并建索引 —— 浏览模式走的是
/// `AppState::browse_cards`(直接查 `card` 表),不经过 FTS,
/// 所以库里得有卡片才看得到东西。
pub(crate) fn fixture_state_with_cards() -> AppState {
    let dir: &'static tempfile::TempDir =
        Box::leak(Box::new(tempfile::tempdir().expect("tempdir")));
    let crawl = dir.path().join("crawl");
    std::fs::create_dir_all(&crawl).expect("mkdir crawl");
    std::fs::write(
        crawl.join("示例-问答.json"),
        r#"{
            "meta": {"title": "示例问答"},
            "questions": [
                {"chapter": "第一章", "num": 1, "q": "什么是网络安全?", "a": "网络系统的防护", "_book": "示例书", "_src": "语料库定义句"}
            ]
        }"#,
    )
    .expect("write crawl fixture");
    let db_path = dir.path().join("cards.db");
    let mut builder = exam_engine::IndexBuilder::open(&db_path).expect("open index");
    builder.rebuild(dir.path()).expect("rebuild");
    let settings = AppSettings {
        data_root: dir.path().to_path_buf(),
        db_path,
        wrong_book_path: Some(dir.path().join("wrong.json")),
        ..Default::default()
    };
    AppState::bootstrap_from(settings)
}
