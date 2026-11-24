//! 临时:把各页的 SSR HTML 落盘,用于跨重构做**字节级**对比(R-051)。
//!
//! 用法:`SSR_DUMP_DIR=/tmp/x cargo test -p exam-app ui::ssr_dump`。
//! 未设 `SSR_DUMP_DIR` 时**跳过**(不是失败)。
//! 用途:UI 重构前后把各页 SSR HTML 落盘做**字节级**对比。

use crate::state::{AppSettings, AppState, DbStatus};
use crate::ui::common::{DbStatusIndicator, DbStatusVariant};
use crate::ui::{AskPage, CardsPage, PracticePage, SettingsPage};
use dioxus::prelude::*;
use dioxus_ssr::render;

fn fixture_state() -> AppState {
    let dir = tempfile::tempdir().expect("tempdir");
    let settings = AppSettings {
        data_root: dir.path().to_path_buf(),
        db_path: dir.path().join("test.db"),
        ..Default::default()
    };
    AppState::bootstrap_from(settings)
}

fn render_page(page: fn() -> Element, state: AppState) -> String {
    fn harness(props: (AppState, fn() -> Element)) -> Element {
        let (state, page) = props;
        use_context_provider(|| state);
        rsx! { {page()} }
    }
    let mut dom = VirtualDom::new_with_props(harness, (state, page));
    dom.rebuild_in_place();
    render(&dom)
}

fn render_bare(node: fn(DbStatus) -> Element, status: DbStatus) -> String {
    fn harness(props: (DbStatus, fn(DbStatus) -> Element)) -> Element {
        let (status, node) = props;
        rsx! { {node(status.clone())} }
    }
    let mut dom = VirtualDom::new_with_props(harness, (status, node));
    dom.rebuild_in_place();
    render(&dom)
}

fn badge(status: DbStatus) -> Element {
    rsx! {
        DbStatusIndicator { status, variant: DbStatusVariant::Badge }
    }
}

fn banner(status: DbStatus) -> Element {
    rsx! {
        DbStatusIndicator { status, variant: DbStatusVariant::Banner }
    }
}

#[test]
fn dump_all_pages() {
    let dir = match std::env::var("SSR_DUMP_DIR") {
        Ok(d) => d,
        Err(_) => {
            // 没给 dump 目录就**跳过**,不是失败 —— 否则默认的 cargo test 会红。
            eprintln!("跳过 SSR dump:未设 SSR_DUMP_DIR");
            return;
        }
    };
    std::fs::create_dir_all(&dir).unwrap();

    fn ask() -> Element {
        rsx! { AskPage {} }
    }
    fn cards() -> Element {
        rsx! { CardsPage {} }
    }
    fn settings() -> Element {
        rsx! { SettingsPage {} }
    }
    fn practice() -> Element {
        rsx! { PracticePage {} }
    }

    std::fs::write(format!("{dir}/ask.html"), render_page(ask, fixture_state())).unwrap();
    std::fs::write(
        format!("{dir}/cards.html"),
        render_page(cards, fixture_state()),
    )
    .unwrap();
    std::fs::write(
        format!("{dir}/settings.html"),
        render_page(settings, fixture_state()),
    )
    .unwrap();
    std::fs::write(
        format!("{dir}/practice.html"),
        render_page(practice, fixture_state()),
    )
    .unwrap();

    let statuses = [
        ("unloaded", DbStatus::Unloaded),
        ("ready0", DbStatus::Ready { questions: 0 }),
        ("ready3", DbStatus::Ready { questions: 3 }),
        ("error", DbStatus::Error("boom".into())),
    ];
    for (name, status) in statuses {
        std::fs::write(
            format!("{dir}/badge-{name}.html"),
            render_bare(badge, status.clone()),
        )
        .unwrap();
        std::fs::write(
            format!("{dir}/banner-{name}.html"),
            render_bare(banner, status.clone()),
        )
        .unwrap();
    }
}
