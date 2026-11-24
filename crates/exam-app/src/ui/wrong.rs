//! WrongBookPage:错题本 + 单题删除 + 全部清空 + 导出 JSON。

use crate::state::AppState;
use dioxus::prelude::*;

#[component]
pub fn WrongBookPage() -> Element {
    let state = use_context::<AppState>();
    let entries = state.wrong_book.entries();
    let mut last_export_path = use_signal(|| Option::<String>::None);
    let mut error_msg = use_signal(|| Option::<String>::None);
    let mut refresh = use_signal(|| 0usize);
    // N2:「全部清空」是**不可撤销**的批量删除 —— 一次误点就抹掉整本错题。
    // 所以分两步:第一次点只**亮出确认条**,第二次点(确认)才真清。
    let mut confirm_clear = use_signal(|| false);

    rsx! {
        main {
            id: "main",
            style: "max-width:880px; margin:0 auto; padding:24px 16px;",
            div {
                style: "display:flex; align-items:center; gap:8px; margin-bottom:16px;",
                h1 { style: "margin:0;", "错题本" }
                span { style: "color:var(--muted);", "{entries.len()} 题" }
                span { style: "flex:1;" }
                button {
                    onclick: {
                        let state = state.clone();
                        move |_| {
                            let home = dirs::home_dir()
                                .map(|h| h.join("Desktop").join("exam-wrong.json"))
                                .unwrap_or_else(|| std::path::PathBuf::from("exam-wrong.json"));
                            match state.wrong_book.export_to(&home) {
                                Ok(_) => {
                                    last_export_path.set(Some(home.to_string_lossy().to_string()));
                                    error_msg.set(None);
                                }
                                Err(e) => error_msg.set(Some(e)),
                            }
                        }
                    },
                    class: "primary",
                    disabled: entries.is_empty(),
                    "导出 JSON"
                }
                button {
                    class: "danger",
                    disabled: entries.is_empty(),
                    onclick: move |_| {
                        // 第一步只亮确认条,不清数据。
                        confirm_clear.set(true);
                    },
                    "全部清空"
                }
            }
            // 错题本文件损坏过:原始字节被挪成了 `.corrupt` 备份。
            // **必须让用户看见** —— 否则「历史被恢复」这件事只有日志知道,
            // 用户只会看到一本空的错题本,以为历史凭空消失了(R-024 的承诺,R-056 补上)。
            if let Some(backup) = state.wrong_book.recovered_from_corrupt() {
                div {
                    style: "padding:10px 14px; margin-bottom:16px; border:1px solid var(--danger); border-radius:6px; color:var(--danger);",
                    "检测到错题本文件损坏 —— 原始数据已保存在:{backup:?};历史条目需手动从该文件恢复。"
                }
            }
            // 确认条:确认 / 取消。数据只在「确认」这一支被清掉。
            if confirm_clear() {
                div {
                    style: "display:flex; align-items:center; gap:8px; padding:10px 12px; margin-bottom:12px; border:1px solid var(--danger); border-radius:8px; background:var(--card);",
                    span { style: "color:var(--danger);", "确认清空全部错题?此操作不可撤销。" }
                    span { style: "flex:1;" }
                    button {
                        class: "danger",
                        style: "padding:4px 10px; font-size:12px;",
                        onclick: {
                            let state = state.clone();
                            move |_| {
                                match state.wrong_book.clear() {
                                    Ok(()) => {
                                        error_msg.set(None);
                                        confirm_clear.set(false);
                                    }
                                    // 写盘失败:内存没动(错题还在),但必须让用户知道
                                    Err(e) => {
                                        error_msg.set(Some(format!("清空失败:{e}")));
                                        confirm_clear.set(false);
                                    }
                                }
                                refresh.set(refresh() + 1);
                            }
                        },
                        "确认清空"
                    }
                    button {
                        class: "secondary",
                        style: "padding:4px 10px; font-size:12px;",
                        onclick: move |_| {
                            confirm_clear.set(false);
                        },
                        "取消"
                    }
                }
            }
            if let Some(p) = last_export_path() {
                p { style: "color:var(--success);", "已导出:{p}" }
            }
            if let Some(e) = error_msg() {
                p { style: "color:var(--danger);", "{e}" }
            }
            if entries.is_empty() {
                p { style: "color:var(--muted);", "暂无错题。Practice 答错自动入库。" }
            } else {
                for e in entries.iter() {
                    {
                        let state = state.clone();
                        let qid = e.question_id.clone();
                        rsx! {
                            div {
                                key: "{e.question_id}",
                                style: "border:1px solid var(--border); border-radius:8px; padding:12px; margin:8px 0; background:var(--card);",
                                div {
                                    style: "color:var(--muted); font-size:12px; display:flex; gap:8px;",
                                    span { "{e.src}" }
                                    span { "·" }
                                    span { "{e.question_id}" }
                                    span { style: "flex:1;" }
                                    button {
                                        class: "danger",
                                        style: "padding:2px 8px; font-size:11px;",
                                        onclick: move |_| {
                                            state.wrong_book.remove(&qid);
                                            refresh.set(refresh() + 1);
                                        },
                                        "删除"
                                    }
                                }
                                p { style: "margin:6px 0;", "{e.question}" }
                                p { style: "margin:0; color:var(--danger);", "我的答案:{e.my_answer}" }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod ssr_tests {
    //! 用 dioxus-ssr 渲染 WrongBookPage → 关键结构断言。
    use super::*;
    use crate::ui::test_support::{fixture_state_with_corrupt_wrong_book, render_page};

    /// 错题本文件损坏过 → 页面必须**显示**这条通知。
    ///
    /// R-024 承诺「损坏时原始字节存证 + 报警」,但 `recovered_from_corrupt()`
    /// 只进了日志,用户看不到 —— 用户只会看到一本空的错题本,以为历史凭空消失。
    #[test]
    fn wrong_page_shows_the_corrupt_backup_notice() {
        fn page() -> Element {
            rsx! { WrongBookPage {} }
        }
        let html = render_page(page, fixture_state_with_corrupt_wrong_book());
        assert!(
            html.contains("检测到错题本文件损坏"),
            "损坏通知必须显示给用户:{html}"
        );
        assert!(
            html.contains(".corrupt"),
            "通知里要给出备份文件的位置:{html}"
        );
    }
}
