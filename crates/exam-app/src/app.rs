//! 应用根:`App` + Router(ShellLayout + Outlet)。

use crate::router::Route;
use crate::state::{apply_theme_to_root, AppState};
use dioxus::prelude::*;
use dioxus_router::Router;

#[component]
pub fn App() -> Element {
    let state = use_context_provider(AppState::bootstrap);
    // 启动时把当前 Theme 写入 html[data-theme],让 CSS 选择器生效。
    apply_theme_to_root(state.settings.read().map(|s| s.theme).unwrap_or_default());

    rsx! {
        style { "{APP_CSS}" }
        Router::<Route> {}
    }
}

const APP_CSS: &str = r#"
:root {
    color-scheme: light dark;
    --bg: #ffffff;
    --fg: #1a1a1a;
    --muted: #6b7280;
    --card: #f8fafc;
    --border: #e5e7eb;
    --accent: #2563eb;
    --accent-fg: #ffffff;
    --danger: #dc2626;
    --success: #16a34a;
    --code-bg: #f3f4f6;
}
@media (prefers-color-scheme: dark) {
    :root {
        --bg: #0b0b0c;
        --fg: #e5e7eb;
        --muted: #9ca3af;
        --card: #15171a;
        --border: #2a2d31;
        --accent: #60a5fa;
        --accent-fg: #0b0b0c;
        --danger: #f87171;
        --success: #4ade80;
        --code-bg: #1f2125;
    }
}
[data-theme="light"] {
    --bg: #ffffff; --fg: #1a1a1a; --muted: #6b7280;
    --card: #f8fafc; --border: #e5e7eb; --accent: #2563eb;
    --accent-fg: #ffffff; --danger: #dc2626; --success: #16a34a;
    --code-bg: #f3f4f6;
}
[data-theme="dark"] {
    --bg: #0b0b0c; --fg: #e5e7eb; --muted: #9ca3af;
    --card: #15171a; --border: #2a2d31; --accent: #60a5fa;
    --accent-fg: #0b0b0c; --danger: #f87171; --success: #4ade80;
    --code-bg: #1f2125;
}
* { box-sizing: border-box; }
html, body, #main { margin: 0; padding: 0; height: 100%; }
body {
    background: var(--bg); color: var(--fg);
    font-family: -apple-system, BlinkMacSystemFont, "Segoe UI",
                 "PingFang SC", "Hiragino Sans GB", "Microsoft YaHei",
                 sans-serif;
    font-size: 14px;
    line-height: 1.55;
}
a { color: var(--accent); text-decoration: none; }
a:hover { text-decoration: underline; }
button {
    cursor: pointer;
    background: var(--card); color: var(--fg);
    border: 1px solid var(--border);
    border-radius: 6px; padding: 6px 12px;
    font-size: 13px;
}
button:hover { border-color: var(--accent); }
button.primary { background: var(--accent); color: var(--accent-fg); border-color: var(--accent); }
button.danger { color: var(--danger); border-color: var(--danger); }
button:disabled { opacity: 0.5; cursor: not-allowed; }
input[type=text], input[type=search], select, textarea {
    background: var(--bg); color: var(--fg);
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 6px 10px;
    font-size: 14px;
    width: 100%;
}
code, pre {
    background: var(--code-bg);
    border-radius: 4px;
    padding: 2px 6px;
    font-family: ui-monospace, "SF Mono", Menlo, Consolas, monospace;
}
hr { border: none; border-top: 1px solid var(--border); }
"#;

#[cfg(test)]
mod ssr_tests {
    //! N1:`use_navigator()` 从 onclick 挪到渲染期之后,Shell 仍要能渲染。
    //!
    //! 旧实现只在事件回调里取这个 hook,渲染期根本不调它 —— 所以这条测试在
    //! 旧实现下**也会绿**(它证明的是「没崩」,不是「行为变了」)。
    //! 它真正的价值是:hook 挪到渲染期之后,整个 Shell(含导航)仍然渲染得出来 ——
    //! 也就是「App 起得来」这件事没被这次重构弄坏。
    use super::*;
    use crate::state::AppSettings;
    use dioxus_ssr::render;

    #[test]
    fn shell_renders_navigation_with_navigator_taken_at_render_scope() {
        fn harness(state: AppState) -> Element {
            use_context_provider(|| state);
            rsx! { Router::<Route> {} }
        }
        let dir = tempfile::tempdir().expect("tempdir");
        let settings = AppSettings {
            data_root: dir.path().to_path_buf(),
            db_path: dir.path().join("test.db"),
            theme: crate::state::Theme::System,
            auto_rebuild: false,
            // 错题本也指向临时目录 —— 默认位置在用户的应用数据目录里,不可重定向。
            wrong_book_path: Some(dir.path().join("wrong.json")),
        };
        let state = AppState::bootstrap_from(settings);

        let mut dom = VirtualDom::new_with_props(harness, state);
        dom.rebuild_in_place();
        let html = render(&dom);
        assert!(html.contains("Practice"), "Shell 应渲染出导航按钮:\n{html}");
    }
}
