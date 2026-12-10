//! PracticePage:逐题刷题 + 判分 + 错题本写入。
//!
//! blank(填空)题(PRD 2026-12-10):按空位数渲染输入框,逐空判分
//! (`exam_engine::blank`,口径与 Python 端一致:归一化匹配 + `/` 同义),
//! 全对才算整题对;空答案提交判错不报错(AC-3/AC-5)。

use crate::state::AppState;
use dioxus::prelude::*;
use exam_engine::blank::{all_correct, grade_blanks};

#[component]
pub fn PracticePage() -> Element {
    let state = use_context::<AppState>();
    let mut questions: Signal<Vec<PracticeQuestion>> = use_signal(Vec::new);
    let mut idx: Signal<usize> = use_signal(|| 0usize);
    let mut picked: Signal<Option<String>> = use_signal(|| Option::<String>::None);
    let mut blank_inputs: Signal<Vec<String>> = use_signal(Vec::new);
    let mut score: Signal<(usize, usize)> = use_signal(|| (0usize, 0usize));
    let mut exit = use_signal(|| false);
    let mut last_action = use_signal(|| Option::<String>::None);

    rsx! {
        main {
            id: "main",
            style: "max-width:760px; margin:0 auto; padding:24px 16px;",
            div {
                style: "display:flex; align-items:center; gap:8px; margin-bottom:16px;",
                button {
                    onclick: {
                        let state = state.clone();
                        move |_| {
                            exit.set(false);
                            idx.set(0);
                            picked.set(None);
                            blank_inputs.set(Vec::new());
                            score.set((0, 0));
                            let guard = state.conn();
                            match guard {
                                Ok(g) => {
                                    let Some(conn) = g.as_ref() else {
                                        last_action.set(Some("DB 未就绪".into()));
                                        return;
                                    };
                                    let stmt = conn.prepare(
                                        "SELECT id, src, question, answer, type, answer_parts FROM q LIMIT 20",
                                    );
                                    match stmt {
                                        Ok(mut stmt) => {
                                            let rows = stmt.query_map([], |r| {
                                                Ok(PracticeQuestion {
                                                    id: r.get(0)?,
                                                    src: r.get(1)?,
                                                    stem: r.get(2)?,
                                                    correct: r.get(3)?,
                                                    qtype: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                                                    answer_parts: parse_parts(
                                                        r.get::<_, Option<String>>(5)?.as_deref(),
                                                    ),
                                                })
                                            });
                                            match rows {
                                                Ok(rs) => {
                                                    let v: Vec<_> = rs.filter_map(|r| r.ok()).collect();
                                                    last_action.set(Some(if v.is_empty() {
                                                        "题库为空".into()
                                                    } else {
                                                        format!("加载 {} 题", v.len())
                                                    }));
                                                    questions.set(v);
                                                }
                                                Err(e) => {
                                                    let msg = e.to_string();
                                                    last_action.set(Some(if msg.contains("answer_parts") {
                                                        "查询失败:索引缺 answer_parts 列 —— 请到 Settings 重建索引(schema v4)".into()
                                                    } else {
                                                        format!("查询失败:{msg}")
                                                    }));
                                                }
                                            }
                                        }
                                        Err(e) => last_action.set(Some(format!("prepare 失败:{e}"))),
                                    }
                                }
                                Err(e) => last_action.set(Some(format!("DB 锁失败:{e}"))),
                            }
                        }
                    },
                    class: "primary",
                    "加载题目"
                }
                span { style: "color:var(--muted);",
                    if !questions.read().is_empty() {
                        "进度 {idx()+1}/{questions.read().len()} 得分 {score().0}/{score().1}"
                    } else {
                        "未加载"
                    }
                }
                span { style: "flex:1;" }
                button {
                    onclick: move |_| exit.set(true),
                    "退出"
                }
            }
            if exit() {
                p { style: "color:var(--muted);", "已退出。" }
            } else if let Some(q) = questions.read().get(idx()) {
                {
                    let is_blank = q.qtype == "blank" && !q.answer_parts.is_empty();
                    let n_blanks = q.answer_parts.len();
                    // 进入新题时把输入框数组对齐到空位数
                    if is_blank && blank_inputs.read().len() != n_blanks {
                        blank_inputs.set(vec![String::new(); n_blanks]);
                    }
                    rsx! {
                        div {
                            style: "border:1px solid var(--border); border-radius:8px; padding:16px; background:var(--card);",
                            div { style: "color:var(--muted); font-size:12px;", "{q.src} · {q.id} · {q.qtype}" }
                            h2 { style: "margin:8px 0; white-space:pre-wrap;", "{q.stem}" }
                            if is_blank {
                                p { style: "color:var(--muted);", "逐空输入后提交;留空判错,不报错" }
                                div { style: "display:flex; flex-direction:column; gap:8px; margin-top:12px;",
                                    for i in 0..n_blanks {
                                        {
                                            let mut inputs = blank_inputs;
                                            rsx! {
                                                input {
                                                    r#type: "text",
                                                    placeholder: "第 {i+1} 空",
                                                    value: "{blank_inputs.read().get(i).cloned().unwrap_or_default()}",
                                                    oninput: move |e| {
                                                        let mut v = inputs.read().clone();
                                                        if let Some(slot) = v.get_mut(i) {
                                                            *slot = e.value().to_string();
                                                        }
                                                        inputs.set(v);
                                                    },
                                                }
                                            }
                                        }
                                    }
                                }
                                button {
                                    class: "primary",
                                    style: "margin-top:12px;",
                                    onclick: {
                                        let state = state.clone();
                                        move |_| {
                                            let qs = questions.read().clone();
                                            let users: Vec<String> = blank_inputs.read().clone();
                                            let Some(cur) = qs.get(idx()) else { return; };
                                            let refs: Vec<&str> =
                                                users.iter().map(|s| s.as_str()).collect();
                                            let per = grade_blanks(&cur.answer_parts, &refs);
                                            let (mut r, mut t) = score();
                                            t += 1;
                                            if all_correct(&per) {
                                                r += 1;
                                                last_action.set(Some("✓ 答对".into()));
                                            } else {
                                                // AC-3:错题本逐空明细 = 逐空对错标记 + 用户每空原文
                                                let marks: String = per
                                                    .iter()
                                                    .enumerate()
                                                    .map(|(i, ok)| {
                                                        let mark = if *ok { "✓" } else { "✗" };
                                                        format!("空{}{}", i + 1, mark)
                                                    })
                                                    .collect::<Vec<_>>()
                                                    .join(" ");
                                                let detail = format!(
                                                    "{} | 答:{}",
                                                    marks,
                                                    users.join("/")
                                                );
                                                let _ = state
                                                    .wrong_book
                                                    .add(&cur.id, &cur.src, &cur.stem, &detail);
                                                last_action.set(Some(format!(
                                                    "✗ 答错 ({marks}; 正确 {})",
                                                    cur.answer_parts.join("、")
                                                )));
                                            }
                                            score.set((r, t));
                                            if idx() + 1 < qs.len() {
                                                idx.set(idx() + 1);
                                                picked.set(None);
                                                blank_inputs.set(Vec::new());
                                            } else {
                                                last_action.set(Some(format!("刷题完成:{r}/{t}")));
                                            }
                                        }
                                    },
                                    "提交 (Enter)"
                                }
                            } else {
                                p { style: "color:var(--muted);", "按 A/B/C/D 选答,点击 提交" }
                                div {
                                    style: "display:flex; gap:8px; margin-top:12px;",
                                    for opt in ["A", "B", "C", "D"] {
                                        button {
                                            class: if picked() == Some(opt.to_string()) { "primary" } else { "" },
                                            onclick: move |_| picked.set(Some(opt.to_string())),
                                            "{opt}"
                                        }
                                    }
                                    button {
                                        class: "primary",
                                        onclick: {
                                            let state = state.clone();
                                            move |_| {
                                                let qs = questions.read().clone();
                                                let p = picked();
                                                if let (Some(cur), Some(pick)) = (qs.get(idx()), p) {
                                                    let correct_contains = cur.correct.to_uppercase().contains(&pick.to_uppercase());
                                                    let (mut r, mut t) = score();
                                                    t += 1;
                                                    if correct_contains {
                                                        r += 1;
                                                        last_action.set(Some(format!("✓ 答对 ({pick})")));
                                                    } else {
                                                        let _ = state.wrong_book.add(&cur.id, &cur.src, &cur.stem, &pick);
                                                        last_action.set(Some(format!(
                                                            "✗ 答错 (你答 {pick}, 正确 {})",
                                                            cur.correct
                                                        )));
                                                    }
                                                    score.set((r, t));
                                                    if idx() + 1 < qs.len() {
                                                        idx.set(idx() + 1);
                                                        picked.set(None);
                                                    } else {
                                                        last_action.set(Some(format!("刷题完成:{r}/{t}")));
                                                    }
                                                }
                                            }
                                        },
                                        disabled: picked().is_none(),
                                        "提交 (Enter)"
                                    }
                                }
                            }
                            if let Some(msg) = last_action() {
                                p {
                                    style: if msg.starts_with("✓") { "margin-top:12px; color:var(--success);" } else { "margin-top:12px; color:var(--danger);" },
                                    "{msg}"
                                }
                            }
                        }
                    }
                }
            } else if let Some(msg) = last_action() {
                p { "{msg}" }
            }
        }
    }
}

#[derive(Debug, Clone)]
struct PracticeQuestion {
    id: String,
    src: String,
    stem: String,
    correct: String,
    /// DB `type` 列("blank" = 填空)
    qtype: String,
    /// DB `answer_parts` 列(JSON 数组;填空题分空答案,顺序即判分顺序)
    answer_parts: Vec<String>,
}

/// `answer_parts` 列(JSON 数组)→ Vec;NULL / 坏 JSON 回退为空(只影响判分粒度,不 panic)。
fn parse_parts(raw: Option<&str>) -> Vec<String> {
    raw.and_then(|s| serde_json::from_str::<Vec<String>>(s).ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_parts_accepts_json_array_and_tolerates_bad_input() {
        assert_eq!(
            parse_parts(Some(r#"["20Kg","腰"]"#)),
            vec!["20Kg".to_string(), "腰".to_string()]
        );
        assert_eq!(parse_parts(Some("null")), Vec::<String>::new());
        assert_eq!(parse_parts(Some("not json")), Vec::<String>::new());
        assert_eq!(parse_parts(None), Vec::<String>::new());
    }
}
