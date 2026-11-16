//! PracticePage:逐题刷题 + 判分 + 错题本写入。

use crate::state::AppState;
use dioxus::prelude::*;
use exam_engine::QuestionType;

#[component]
pub fn PracticePage() -> Element {
    let state = use_context::<AppState>();
    let mut questions: Signal<Vec<PracticeQuestion>> = use_signal(Vec::new);
    let mut idx: Signal<usize> = use_signal(|| 0usize);
    let mut picked: Signal<Option<String>> = use_signal(|| Option::<String>::None);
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
                            score.set((0, 0));
                            let guard = state.conn();
                            match guard {
                                Ok(g) => {
                                    let Some(conn) = g.as_ref() else {
                                        last_action.set(Some("DB 未就绪".into()));
                                        return;
                                    };
                                    let stmt = conn.prepare(
                                        "SELECT id, src, question, answer, type FROM q LIMIT 20",
                                    );
                                    match stmt {
                                        Ok(mut stmt) => {
                                            let rows = stmt.query_map([], |r| {
                                                Ok(PracticeQuestion {
                                                    id: r.get(0)?,
                                                    src: r.get(1)?,
                                                    stem: r.get(2)?,
                                                    correct: r.get(3)?,
                                                    // `q.type` 存的是 `QuestionType::as_str()`
                                                    // ("single"/"multiple"/"judge"/"fill"/"unknown"),
                                                    // 判题要按题型分语义,必须把它取出来。
                                                    qtype: QuestionType::from_str_loose(
                                                        r.get::<_, Option<String>>(4)?
                                                            .as_deref()
                                                            .unwrap_or(""),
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
                                                Err(e) => last_action.set(Some(format!("查询失败:{e}"))),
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
                div {
                    style: "border:1px solid var(--border); border-radius:8px; padding:16px; background:var(--card);",
                    div { style: "color:var(--muted); font-size:12px;", "{q.src} · {q.id}" }
                    h2 { style: "margin:8px 0;", "{q.stem}" }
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
                                        let ok = is_correct(&cur.correct, &pick, &cur.qtype);
                                        let (mut r, mut t) = score();
                                        t += 1;
                                        if ok {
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
                    if let Some(msg) = last_action() {
                        p {
                            style: if msg.starts_with("✓") { "margin-top:12px; color:var(--success);" } else { "margin-top:12px; color:var(--danger);" },
                            "{msg}"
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
    qtype: QuestionType,
}

/// 判题纯函数:按题型语义比较「标准答案」与「用户选择」。
///
/// **旧实现是 `contains`(子串包含)—— 判题逻辑本身就是产品核心,错在这里后果最大。**
///
/// 索引层把 `answer_keys` 用 `/` 拼成 `q.answer` 一列
/// (`exam-engine/src/index.rs`:`let answer = q.answer_keys.join("/")`),于是:
/// - 多选题答案是 `"A/B"`,用户只选了 A → `"A/B".contains("A")` = true → **判对**;
///   而且答对的题**不进错题本**,错题就这么从错题本里消失了;
/// - 填空题答案是 `"30分钟"`,用户填 `"3"` → 子串 → **判对**;
/// - 判断题答案是 `"A"`(真语料里 judge 的 `answerKeys` 恒为 A/B),
///   文本形式 `"正确"` vs `"对"` → `"正确".contains("对")` = false → 语义对也判错。
///
/// 改成按题型分语义(分支见下),每一条都有表驱动测试钉住。
///
/// | 题型 | 规则 |
/// |------|------|
/// | 多选 `Multiple` | 集合相等(按 `/`、`、` 切分后比较,**顺序无关**) |
/// | 单选 `Single` | 归一化后严格相等 |
/// | 判断 `Judge` | 布尔等价(`A`/`对`/`正确`/`true`/`T` ↔ `B`/`错`/`错误`/`false`/`F`) |
/// | 填空 `Fill` | 归一化后精确相等(**不做子串匹配**) |
/// | 未知 `Unknown` | 归一化后严格相等(保守默认) |
///
/// 「归一化」= 全角转半角 + 去首尾空白 + 连续空白压成一个空格 + 小写。
pub(crate) fn is_correct(correct: &str, picked: &str, qtype: &QuestionType) -> bool {
    // 没选 → 一律判错。UI 里「提交」按钮是 `disabled: picked().is_none()`,
    // 但纯函数不该依赖调用方守规矩。
    if picked.trim().is_empty() {
        return false;
    }
    match qtype {
        QuestionType::Multiple => {
            let want = answer_set(correct);
            let got = answer_set(picked);
            !want.is_empty() && want == got
        }
        QuestionType::Judge => match (truthy(correct), truthy(picked)) {
            (Some(a), Some(b)) => a == b,
            // 认不出来的写法(例如 `"X"`)→ 退回严格相等,而不是 `contains`。
            _ => normalized(correct) == normalized(picked),
        },
        // 单选 / 填空 / 未知题型:归一化后精确相等。
        QuestionType::Single | QuestionType::Fill | QuestionType::Unknown => {
            let want = normalized(correct);
            !want.is_empty() && want == normalized(picked)
        }
    }
}

/// 归一化:全角 → 半角、去首尾空白、内部连续空白压成一个空格、小写。
///
/// 全角折叠是因为中文输入法默认打出全角数字/字母(`３０分钟`、`Ａ`),
/// 用户手输的答案跟题库里的半角写法应该判成同一个。
fn normalized(s: &str) -> String {
    let folded: String = s.chars().map(fold_width).collect();
    let lowered = folded.to_lowercase();
    let mut out = String::with_capacity(lowered.len());
    let mut pending_space = false;
    for ch in lowered.chars() {
        if ch.is_whitespace() {
            // 记住"这里有空白",但先不落盘 —— 这样首尾空白会被自然吃掉。
            pending_space = true;
            continue;
        }
        if pending_space && !out.is_empty() {
            out.push(' ');
        }
        pending_space = false;
        out.push(ch);
    }
    out
}

/// 全角 ASCII(`U+FF01..=U+FF5E`)→ 半角;全角空格(`U+3000`)→ 半角空格。
fn fold_width(c: char) -> char {
    match c {
        '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
        '\u{3000}' => ' ',
        _ => c,
    }
}

/// 多选题答案 → 归一化后的**集合**(排序 + 去重,于是顺序无关、重复无关)。
///
/// 切分符:`/`(索引层 `answer_keys.join("/")` 用的就是它)和 `、`(部分题库手写)。
fn answer_set(s: &str) -> Vec<String> {
    let mut v: Vec<String> = s
        .split(['/', '、'])
        .map(normalized)
        .filter(|t| !t.is_empty())
        .collect();
    v.sort();
    v.dedup();
    v
}

/// 判断题布尔化:认得 → `Some(true/false)`;认不出 → `None`。
///
/// **字母形式的依据(不是拍脑袋)**:核对真语料
/// `/Users/hgxszhj/x_videos-dowloads/exam-lookup/banks/` 下 17 个 bank JSON、1768 题:
/// 366 道 judge 题的 `answerKeys` **恒为** `["A"]`(226 题)或 `["B"]`(140 题),
/// 且与 `answerText` 的对应 100% 一致 —— `A` ↔ `正确`/`对`,`B` ↔ `错误`/`错`,零例外。
/// 所以 `A`=真、`B`=假是语料事实。
///
/// 文本形式(`正确`/`对`/`true`/`T` ↔ `错误`/`错`/`false`/`F`)覆盖 `answerText` 侧
/// 与用户直接输入的场景。
fn truthy(s: &str) -> Option<bool> {
    match normalized(s).as_str() {
        "a" | "t" | "true" | "对" | "正确" => Some(true),
        "b" | "f" | "false" | "错" | "错误" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod grading_tests {
    //! T5:判题纯函数 `is_correct` 的表驱动测试。
    //!
    //! 这些用例是**按真语料写的**,不是按想象写的。真语料
    //! (`/Users/hgxszhj/x_videos-dowloads/exam-lookup/banks/`,17 个 bank JSON、1768 题):
    //! - 题型只有 `single`(1096)/`multiple`(306)/`judge`(366),**没有 fill**;
    //! - `answer_keys` 长度分布:单选/判断题恒为 1,多选题 2~6 个 → 索引层
    //!   `join("/")` 后多选题答案形如 `"A/B/C"`;
    //! - judge 题的 `answerKeys` 恒为 `["A"]`(226)或 `["B"]`(140),
    //!   且 `A` ↔ `正确`/`对`、`B` ↔ `错误`/`错`,零例外。
    //!
    //! 旧实现是 `correct.to_uppercase().contains(&pick.to_uppercase())`,
    //! 下面标了 `contains 会判错` 的用例正是它判错的那些输入。
    use super::*;

    struct Case {
        name: &'static str,
        qtype: QuestionType,
        correct: &'static str,
        picked: &'static str,
        want: bool,
    }

    /// 表驱动用例。
    ///
    /// `#[rustfmt::skip]`:`Case` 一行一条才读得懂 —— 默认 rustfmt 会把每条
    /// 展开成 8 行,46 条就是 370 行噪声,反而看不出这是张表。
    #[rustfmt::skip]
    const CASES: &[Case] = &[
        // ---- 多选:集合相等,不是包含 ----
        Case { name: "multi/只选一个 → 错(旧 contains 判对)", qtype: QuestionType::Multiple, correct: "A/B", picked: "A", want: false },
        Case { name: "multi/只选另一个 → 错(旧 contains 也判对)", qtype: QuestionType::Multiple, correct: "A/B", picked: "B", want: false },
        Case { name: "multi/全集相等 → 对", qtype: QuestionType::Multiple, correct: "A/B", picked: "A/B", want: true },
        Case { name: "multi/顺序无关 → 对", qtype: QuestionType::Multiple, correct: "A/B/C", picked: "C/B/A", want: true },
        Case { name: "multi/顿号分隔 → 对", qtype: QuestionType::Multiple, correct: "A、B", picked: "B/A", want: true },
        Case { name: "multi/无分隔的 AB 算一个整体 → 错", qtype: QuestionType::Multiple, correct: "AB", picked: "A", want: false },
        Case { name: "multi/无分隔的 AB 与自己相等 → 对", qtype: QuestionType::Multiple, correct: "AB", picked: "AB", want: true },
        Case { name: "multi/多选一个 → 错", qtype: QuestionType::Multiple, correct: "A/B", picked: "A/B/C", want: false },
        Case { name: "multi/少选一个 → 错", qtype: QuestionType::Multiple, correct: "A/B/C", picked: "A/B", want: false },
        Case { name: "multi/单字母答案集合相等 → 对", qtype: QuestionType::Multiple, correct: "A", picked: "A", want: true },
        Case { name: "multi/大小写无关 → 对", qtype: QuestionType::Multiple, correct: "A/B", picked: "a/b", want: true },
        Case { name: "multi/空标准答案 → 错", qtype: QuestionType::Multiple, correct: "", picked: "A", want: false },
        // ---- 单选:归一化后严格相等 ----
        Case { name: "single/完全一致 → 对", qtype: QuestionType::Single, correct: "A", picked: "A", want: true },
        Case { name: "single/选了别的 → 错", qtype: QuestionType::Single, correct: "A", picked: "B", want: false },
        Case { name: "single/大小写无关 → 对", qtype: QuestionType::Single, correct: "A", picked: "a", want: true },
        Case { name: "single/全角字母 == 半角 → 对", qtype: QuestionType::Single, correct: "Ａ", picked: "A", want: true },
        Case { name: "single/首尾空白被吃掉 → 对", qtype: QuestionType::Single, correct: " A ", picked: "A", want: true },
        Case { name: "single/子串不算对(旧 contains 判对)", qtype: QuestionType::Single, correct: "AB", picked: "A", want: false },
        Case { name: "single/空标准答案 → 错", qtype: QuestionType::Single, correct: "", picked: "A", want: false },
        // ---- 判断:布尔等价 ----
        // 字母形式来自真语料:judge 的 answerKeys 恒为 A/B,A=正确、B=错误。
        Case { name: "judge/A=真,选 A → 对", qtype: QuestionType::Judge, correct: "A", picked: "A", want: true },
        Case { name: "judge/A=真,选 B → 错", qtype: QuestionType::Judge, correct: "A", picked: "B", want: false },
        Case { name: "judge/B=假,选 A → 错", qtype: QuestionType::Judge, correct: "B", picked: "A", want: false },
        Case { name: "judge/B=假,选 B → 对", qtype: QuestionType::Judge, correct: "B", picked: "B", want: true },
        // 文本形式:answerText 侧 + 用户直接输入
        Case { name: "judge/正确 vs 对 → 对(旧 contains 判错)", qtype: QuestionType::Judge, correct: "正确", picked: "对", want: true },
        Case { name: "judge/正确 vs true → 对", qtype: QuestionType::Judge, correct: "正确", picked: "true", want: true },
        Case { name: "judge/正确 vs T → 对", qtype: QuestionType::Judge, correct: "正确", picked: "T", want: true },
        Case { name: "judge/错误 vs 错 → 对(同义)", qtype: QuestionType::Judge, correct: "错误", picked: "错", want: true },
        Case { name: "judge/错误 vs false → 对(同义)", qtype: QuestionType::Judge, correct: "错误", picked: "false", want: true },
        Case { name: "judge/错误 vs F → 对(同义)", qtype: QuestionType::Judge, correct: "错误", picked: "F", want: true },
        Case { name: "judge/正确 vs 错误 → 错", qtype: QuestionType::Judge, correct: "正确", picked: "错误", want: false },
        Case { name: "judge/认不出的写法退回严格相等(同值)", qtype: QuestionType::Judge, correct: "X", picked: "x", want: true },
        Case { name: "judge/认不出的写法退回严格相等(异值)", qtype: QuestionType::Judge, correct: "X", picked: "Y", want: false },
        // ---- 填空:归一化后精确相等,绝不含子串 ----
        Case { name: "fill/完全一致 → 对", qtype: QuestionType::Fill, correct: "30分钟", picked: "30分钟", want: true },
        Case { name: "fill/子串 → 错(旧 contains 判对)", qtype: QuestionType::Fill, correct: "30分钟", picked: "3", want: false },
        Case { name: "fill/子串(分钟) → 错", qtype: QuestionType::Fill, correct: "30分钟", picked: "分钟", want: false },
        Case { name: "fill/全角数字 == 半角 → 对", qtype: QuestionType::Fill, correct: "30分钟", picked: "３０分钟", want: true },
        Case { name: "fill/连续空白压成一个 → 对", qtype: QuestionType::Fill, correct: "30 分钟", picked: "30  分钟", want: true },
        Case { name: "fill/大小写无关 → 对", qtype: QuestionType::Fill, correct: "30Minutes", picked: "30minutes", want: true },
        Case { name: "fill/首尾空白被吃掉 → 对", qtype: QuestionType::Fill, correct: " 30分钟 ", picked: "30分钟", want: true },
        Case { name: "fill/差一个字 → 错", qtype: QuestionType::Fill, correct: "30分钟", picked: "20分钟", want: false },
        // ---- 边界 ----
        Case { name: "边界/单选空选择 → 错", qtype: QuestionType::Single, correct: "A", picked: "", want: false },
        Case { name: "边界/多选空选择 → 错", qtype: QuestionType::Multiple, correct: "A/B", picked: "", want: false },
        Case { name: "边界/判断空选择 → 错", qtype: QuestionType::Judge, correct: "A", picked: "", want: false },
        Case { name: "边界/填空空选择 → 错", qtype: QuestionType::Fill, correct: "30分钟", picked: "", want: false },
        Case { name: "边界/全空 → 错", qtype: QuestionType::Single, correct: "", picked: "", want: false },
        Case { name: "边界/未知题型走严格相等(同值)", qtype: QuestionType::Unknown, correct: "A", picked: "A", want: true },
        Case { name: "边界/未知题型不走包含(旧 contains 判对)", qtype: QuestionType::Unknown, correct: "AB", picked: "A", want: false },
    ];

    #[test]
    fn is_correct_matches_table() {
        let mut failed = Vec::new();
        for c in CASES {
            let got = is_correct(c.correct, c.picked, &c.qtype);
            if got != c.want {
                failed.push(format!(
                    "{}: is_correct({:?}, {:?}, {:?}) = {}, 期望 {}",
                    c.name, c.correct, c.picked, c.qtype, got, c.want
                ));
            }
        }
        assert!(
            failed.is_empty(),
            "判题语义不符 ({} 条失败):\n{}",
            failed.len(),
            failed.join("\n")
        );
    }

    /// 真语料回归:`q.answer` 是 `answer_keys.join("/")`,所以多选题答案必然带 `/`。
    /// 旧谓词(`contains`)会把"只选了一个"判对 —— 这条用例专门钉住它。
    #[test]
    fn multi_partial_pick_is_never_correct() {
        assert!(!is_correct("A/B", "A", &QuestionType::Multiple));
        assert!(!is_correct("A/B", "B", &QuestionType::Multiple));
        assert!(!is_correct("B/C/D", "C", &QuestionType::Multiple));
    }

    /// 填空题不能靠子串蒙对 —— 旧谓词 `"30分钟".contains("3")` 会判对。
    #[test]
    fn fill_substring_is_never_correct() {
        assert!(!is_correct("30分钟", "3", &QuestionType::Fill));
        assert!(!is_correct("30分钟", "分钟", &QuestionType::Fill));
        assert!(is_correct("30分钟", "30分钟", &QuestionType::Fill));
    }
}
