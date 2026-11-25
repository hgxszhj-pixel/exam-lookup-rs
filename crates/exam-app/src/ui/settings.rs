//! SettingsPage:主题 / data root / db path 设置 + 持久化 + 重建索引(Phase H)。

use crate::state::{apply_theme_to_root, save_settings, AppSettings, AppState, DbStatus, Theme};
use dioxus::prelude::*;

#[component]
pub fn SettingsPage() -> Element {
    let state = use_context::<AppState>();
    let current = state
        .settings
        .read()
        .ok()
        .map(|s| s.clone())
        .unwrap_or_default();
    let mut data_root = use_signal(|| current.data_root.to_string_lossy().to_string());
    let mut db_path = use_signal(|| current.db_path.to_string_lossy().to_string());
    let mut theme = use_signal(|| current.theme);
    let mut auto_rebuild = use_signal(|| current.auto_rebuild);
    let mut last_msg = use_signal(|| Option::<String>::None);
    let mut rebuild_msg = use_signal(|| Option::<String>::None);
    let mut rebuilding = use_signal(|| false);

    rsx! {
        main {
            id: "main",
            style: "max-width:760px; margin:0 auto; padding:24px 16px;",
            h1 { "设置" }
            // ── 当前 DB 状态徽章 ──────────────────────────────────────────
            {
                let s = state.db_status_snapshot();
                match s {
                    DbStatus::Ready { questions } => rsx! {
                        p { style: "margin:8px 0; color:var(--success);",
                            "DB 已就绪 — {questions} 道题" }
                    },
                    DbStatus::Error(e) => rsx! {
                        p { style: "margin:8px 0; color:var(--danger);", "DB 错误:{e}" }
                    },
                    DbStatus::Unloaded => rsx! {
                        p { style: "margin:8px 0; color:var(--muted);", "DB 未加载" }
                    },
                }
            }
            div {
                style: "margin:16px 0;",
                label {
                    style: "display:block; margin-bottom:4px; color:var(--muted);",
                    "data_root 题库目录"
                }
                input {
                    r#type: "text",
                    value: "{data_root}",
                    oninput: move |e| data_root.set(e.value().to_string()),
                }
            }
            div {
                style: "margin:16px 0;",
                label {
                    style: "display:block; margin-bottom:4px; color:var(--muted);",
                    "db_path 索引文件"
                }
                input {
                    r#type: "text",
                    value: "{db_path}",
                    oninput: move |e| db_path.set(e.value().to_string()),
                }
            }
            div {
                style: "margin:16px 0;",
                label {
                    style: "display:block; margin-bottom:4px; color:var(--muted);",
                    "主题"
                }
                div {
                    style: "display:flex; align-items:center; gap:8px;",
                    select {
                        style: "flex:1;",
                        // T4c:把 select 的**当前值**绑到主题状态上。
                        //
                        // 原来只给每个 option 打 `selected:` —— 那是「默认选中」属性。
                        // 用户点过一次之后,浏览器就不再跟随 `selected` 属性的变化
                        // (HTML 规范:属性改的是 defaultSelected,不是当前选中项)⇒
                        // 旁边的「↻」按钮改了主题之后,这个下拉框**还显示旧值**,
                        // 也就是下拉框在说谎。`value:` 绑状态才是「受控」的写法。
                        value: theme().as_str(),
                        onchange: move |e| {
                            let next = match e.value().as_str() {
                                "light" => Theme::Light,
                                "dark" => Theme::Dark,
                                _ => Theme::System,
                            };
                            theme.set(next);
                            // Phase I+:主题实时预览,选中即生效;「保存」按钮只负责落盘。
                            apply_theme_to_root(next);
                        },
                        option { value: "system", selected: theme() == Theme::System, "跟随系统" }
                        option { value: "light",  selected: theme() == Theme::Light,  "亮色" }
                        option { value: "dark",   selected: theme() == Theme::Dark,   "暗色" }
                    }
                    button {
                        class: "secondary",
                        style: "padding:4px 10px; font-size:12px;",
                        title: "依次切换:跟随系统 → 亮色 → 暗色",
                        onclick: move |_| {
                            let next = match theme() {
                                Theme::System => Theme::Light,
                                Theme::Light => Theme::Dark,
                                Theme::Dark => Theme::System,
                            };
                            theme.set(next);
                            apply_theme_to_root(next);
                        },
                        "↻"
                    }
                }
            }
            // ── 主题色板预览(零事件:跟随根 data-theme / 当前 CSS 变量) ──
            div {
                style: "display:flex; gap:6px; margin:6px 0 4px;",
                div { title: "bg",     style: "width:28px; height:28px; border-radius:4px; background:var(--bg);     border:1px solid var(--border);" }
                div { title: "card",   style: "width:28px; height:28px; border-radius:4px; background:var(--card);   border:1px solid var(--border);" }
                div { title: "accent", style: "width:28px; height:28px; border-radius:4px; background:var(--accent); border:1px solid var(--border);" }
                div { title: "success",style: "width:28px; height:28px; border-radius:4px; background:var(--success);border:1px solid var(--border);" }
                div { title: "danger", style: "width:28px; height:28px; border-radius:4px; background:var(--danger); border:1px solid var(--border);" }
                span { style: "margin-left:8px; color:var(--muted); font-size:12px; align-self:center;",
                    match theme() {
                        Theme::System => "跟随系统(随 macOS 切换)",
                        Theme::Light => "亮色 · 白底蓝点",
                        Theme::Dark => "暗色 · 黑底蓝点",
                    }
                }
            }
            // ── Phase M:data_root 自动重建 toggle ────────────────────────
            div {
                style: "margin:16px 0; padding:8px 12px; border:1px solid var(--border); border-radius:6px;",
                label {
                    style: "display:flex; align-items:center; gap:8px; cursor:pointer;",
                    input {
                        r#type: "checkbox",
                        checked: auto_rebuild(),
                        onchange: {
                            let state = state.clone();
                            move |e| {
                                let next = e.value() == "true";
                                auto_rebuild.set(next);
                                // P1-3:watcher 停/启会 join 旧线程(最多阻塞一个 poll 周期,
                                // 或当前正在跑的重建的剩余时间)→ 放后台线程,别卡 UI。
                                let state_bg = state.clone();
                                std::thread::spawn(move || {
                                    // ⚠ 用 `sync_watcher` 而不是 `ensure_watcher`:
                                    // `ensure_watcher` **不会**跟着改过的 data_root 走
                                    // (它只在「还没在跑」时才启动,跑着的时候路径变了
                                    // 它不管)⇒ 「改了路径 + 勾上启用」会监听**旧**路径。
                                    // `sync_watcher(enabled)` 才会「停旧起新」。
                                    // 见 R-061 F5。
                                    state_bg.sync_watcher(next);
                                });
                            }
                        },
                    }
                    span { "data_root 变化时自动重建索引" }
                }
                p {
                    style: "margin:6px 0 0 24px; color:var(--muted); font-size:12px;",
                    if auto_rebuild() {
                        "已启用 — 监听 data_root 文件变化(300ms debounce)"
                    } else {
                        "未启用 — 需手动点「重建索引」"
                    }
                }
            }
            div {
                style: "display:flex; gap:12px; margin-top:8px;",
                button {
                    class: "primary",
                    onclick: {
                        let state = state.clone();
                        move |_| {
                            // 错题本路径不在表单里 —— 从当前设置带过去,
                            // 否则点一次「保存」就把它悄悄重置成默认位置了。
                            let wrong_book_path = state
                                .settings
                                .read()
                                .map(|s| s.wrong_book_path.clone())
                                .unwrap_or(None);
                            let new_settings = AppSettings {
                                theme: theme(),
                                data_root: std::path::PathBuf::from(data_root()),
                                db_path: std::path::PathBuf::from(db_path()),
                                auto_rebuild: auto_rebuild(),
                                wrong_book_path,
                            };
                            match save_settings(&new_settings) {
                                Ok(_) => {
                                    apply_theme_to_root(new_settings.theme);
                                    if let Ok(mut g) = state.settings.write() {
                                        *g = new_settings.clone();
                                    }
                                    // Phase M+:data_root 变化时强制重启 watcher,使监听新路径。
                                    // P1-3:`sync_watcher` 会 join 旧线程 → 放后台线程,别卡 UI。
                                    let watcher_state = state.clone();
                                    let auto = new_settings.auto_rebuild;
                                    std::thread::spawn(move || watcher_state.sync_watcher(auto));
                                    last_msg.set(Some("已保存(主题立即生效;auto_rebuild 开时 data_root 变化自动重启 watcher)".into()));
                                }
                                Err(e) => last_msg.set(Some(e)),
                            }
                        }
                    },
                    "保存"
                }
                button {
                    class: "secondary",
                    disabled: "{rebuilding()}",
                    onclick: {
                        let state = state.clone();
                        move |_| {
                            rebuilding.set(true);
                            rebuild_msg.set(Some("重建中…".into()));
                            // 用 settings 里 *当前* 的 data_root / db_path,而不是未保存的 signal 值,
                            // 避免"编辑了但没保存就重建"的歧义。
                            let (root, dbp) = match state.settings.read() {
                                Ok(s) => (s.data_root.clone(), s.db_path.clone()),
                                Err(_) => {
                                    rebuild_msg.set(Some("读取设置失败".into()));
                                    rebuilding.set(false);
                                    return;
                                }
                            };
                            // P1-4:重建是 IO 密集(读全部题库 JSON + 写 SQLite)→ 放**后台 OS 线程**。
                            // 旧实现直接在 UI 线程同步重建:
                            //   1) 窗口全程无响应(拿不到事件、不重绘);
                            //   2) `rebuilding.set(true)` 与 `set(false)` 在同一个同步回调里,
                            //      中间没有让出点 → "重建中…" 永远渲染不出来。
                            //
                            // 「起线程 → 干活 → 送回结果」这一段抽在 `background::run_in_background`
                            // 里 —— 因为 SSR **不派发 DOM 事件**,写在 onclick 里的话
                            // 这条链路**没法测**(见 `background.rs` 的模块注释)。
                            let state_bg = state.clone();
                            // 结果回到 **UI 线程** 再更新 signal —— signal 只能在 UI 线程写,
                            // 否则不会触发重渲染。
                            dioxus::prelude::spawn(async move {
                                let msg = match crate::background::run_in_background(
                                    "manual-rebuild",
                                    move || {
                                        match state_bg.rebuild_index(&root, &dbp) {
                                            Ok(stats) => format!(
                                                "重建完成:banks={} questions={} cards={} errors={}",
                                                stats.banks, stats.questions, stats.cards, stats.errors
                                            ),
                                            Err(e) => e.to_string(),
                                        }
                                    },
                                )
                                .await
                                {
                                    crate::background::BackgroundResult::Done(msg) => msg,
                                    crate::background::BackgroundResult::SpawnFailed(e) => {
                                        format!("重建线程启动失败:{e}")
                                    }
                                    crate::background::BackgroundResult::Lost => {
                                        "重建线程异常退出".to_string()
                                    }
                                };
                                rebuild_msg.set(Some(msg));
                                rebuilding.set(false);
                            });
                        }
                    },
                    if rebuilding() { "重建中…" } else { "重建索引" }
                }
            }
            if let Some(m) = last_msg() {
                p { style: "margin-top:12px; color:var(--success);", "{m}" }
            }
            if let Some(m) = rebuild_msg() {
                p { style: "margin-top:12px; color:var(--muted);", "{m}" }
            }
        }
    }
}

#[cfg(test)]
mod ssr_tests {
    //! Phase P:用 dioxus-ssr 渲染 SettingsPage → 关键结构 + 条件文字断言。
    //!
    //! 这些是**结构化**断言(不是 golden file),目标:
    //! 1. 关键 UI 元素(title / theme select / data_root input / db_path input /
    //!    auto_rebuild checkbox / 保存 + 重建按钮)必须存在
    //! 2. auto_rebuild 状态切换的副标题文字("已启用" / "未启用")必须正确
    //!
    //! 防 Phase M / Phase I+ 后续重构误删关键结构。
    use super::*;
    use crate::state::AppSettings;
    use crate::ui::test_support::{fixture_state_with_auto_rebuild, render_page};

    /// Settings 页入口 —— 必须是**无捕获**的 `fn() -> Element` 才能配合
    /// `VirtualDom::new_with_props`(Dioxus 0.7 严格约束:只接无 capture 的
    /// fn pointer)。夹具与渲染机制住在 `ui::test_support`,只此一份(R-051)。
    fn page() -> Element {
        rsx! { SettingsPage {} }
    }

    /// T4c:主题下拉框必须**显示当前主题**。
    ///
    /// 原来只给每个 option 打 `selected:` —— 那是「默认选中」属性;用户点过一次之后,
    /// 浏览器就不再跟随 `selected` 的变化(HTML 规范:属性改的是 defaultSelected),
    /// 于是旁边的「↻」按钮改了主题之后,下拉框还显示旧值 ⇒ 下拉框在说谎。
    /// 现在 select 的 `value` 绑到主题状态上。
    #[test]
    fn theme_select_reflects_the_current_theme() {
        let dir = tempfile::tempdir().expect("tempdir");
        let settings = AppSettings {
            data_root: dir.path().to_path_buf(),
            db_path: dir.path().join("test.db"),
            theme: Theme::Dark,
            auto_rebuild: false,
            // 错题本也指向临时目录 —— 默认位置在用户的应用数据目录里,不可重定向。
            wrong_book_path: Some(dir.path().join("wrong.json")),
        };
        let html = render_page(page, AppState::bootstrap_from(settings));

        // 下拉框的当前值必须跟着主题走(不是只在 option 上打 selected)。
        // 断言要看**select 自己的开标签** —— option 上也有 `value="dark"`,
        // 断言整段 HTML 会误命中 option(第一版就是这么写成空断言的)。
        let select_tag = html
            .split("<select")
            .nth(1)
            .and_then(|rest| rest.split('>').next())
            .unwrap_or_default();
        assert!(
            select_tag.contains(r#"value="dark""#),
            "下拉框当前值应绑定到主题(不是只在 option 上打 selected):\
             select 开标签 = {select_tag}\n{html}"
        );
    }

    #[test]
    fn settings_page_contains_key_sections_when_disabled() {
        let html = render_page(page, fixture_state_with_auto_rebuild(false));

        // 关键结构
        assert!(html.contains("设置"), "页面标题 '设置' 必须出现");
        assert!(html.contains("data_root 题库目录"), "data_root 标签");
        assert!(html.contains("db_path 索引文件"), "db_path 标签");
        assert!(
            html.contains("data_root 变化时自动重建索引"),
            "auto_rebuild 卡片"
        );
        assert!(html.contains("保存"), "保存按钮");
        assert!(html.contains("重建索引"), "重建按钮");

        // auto_rebuild=false → 显示 "未启用"
        assert!(
            html.contains("未启用"),
            "auto_rebuild=false 时必须显示 '未启用' 副标题"
        );
        assert!(
            !html.contains("已启用"),
            "auto_rebuild=false 时不应出现 '已启用'"
        );
    }

    #[test]
    fn settings_page_shows_enabled_text_when_auto_rebuild_on() {
        let html = render_page(page, fixture_state_with_auto_rebuild(true));

        assert!(
            html.contains("已启用"),
            "auto_rebuild=true 时必须显示 '已启用' 副标题"
        );
        assert!(
            !html.contains("未启用"),
            "auto_rebuild=true 时不应出现 '未启用'"
        );
        assert!(html.contains("300ms debounce"), "debounce 描述文字应展示");
    }
}
