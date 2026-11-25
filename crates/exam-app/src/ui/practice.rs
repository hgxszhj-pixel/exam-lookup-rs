//! PracticePage:逐题刷题 + 判分 + 错题本写入。
//!
//! **题目批次是有序且可翻页的**(L6)。旧实现是
//! `SELECT id, src, question, answer, type FROM q LIMIT 20` —— 没有 `ORDER BY`、
//! 没有 `OFFSET`,于是每次会话拿到的都是**同样的前 20 题、同样的顺序**,
//! 而且用户永远练不到第 21 题。
//! 现在:按 `(src, id)` 排序取一个**窗口**,窗口起点随机(每次「加载题目」换一批),
//! 并且可以用「下一组」一路翻完整个题库。
//!
//! **读不出来的行不再被静默丢掉**(L6b),**错题本写失败会告诉用户**(L6c)。

use std::collections::{HashMap, HashSet};

use crate::state::AppState;
use dioxus::prelude::*;
use exam_engine::{BankOption, QuestionType};
use rusqlite::Connection;

/// 一批练习题的条数。
pub(crate) const PRACTICE_BATCH: usize = 20;

/// **一页显示几道题**。
///
/// 用户要求:一题一题地翻太慢,一页 5 道更好(2026-11-21)。批次仍是 20 道
/// (一次「下一组」换一批),页只是批次内的切分单位。
pub(crate) const PRACTICE_PAGE_SIZE: usize = 5;

/// 选一批题目的窗口起点(纯函数,可单测)。
///
/// - `total` = 题库总题数,`limit` = 本批条数,`seed` = 随机种子;
/// - `total <= limit` → 0(一次装得下,不用翻页);
/// - 否则 → `[0, total - limit]` 里的一个起点(由种子决定)。
///
/// 旧实现没有窗口概念,固定 `LIMIT 20` → 每次都是同样的 20 题。
pub(crate) fn batch_offset(total: usize, limit: usize, seed: u64) -> usize {
    if total <= limit {
        return 0;
    }
    let span = (total - limit + 1) as u64;
    (seed % span) as usize
}

/// 下一批的窗口起点(纯函数,可单测)。
///
/// 走到题库末尾就**绕回 0** —— 于是用户能把整个题库练完,
/// 而不是永远卡在前 20 题。
pub(crate) fn next_offset(current: usize, limit: usize, total: usize) -> usize {
    if total <= limit {
        return 0;
    }
    let next = current + limit;
    if next + limit > total {
        0
    } else {
        next
    }
}

/// 批次种子:每次「加载题目」换一个,于是每次拿到的题目都不一样。
fn batch_seed() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0)
}

/// 一批练习题的加载结果。
struct PracticeBatch {
    /// 成功读出来的题。
    questions: Vec<PracticeQuestion>,
    /// **读不出来**的行数(列类型对不上等)—— 不静默丢弃,要让用户看见。
    failed: usize,
    /// 首条读失败的原因。
    first_error: String,
    /// 题干为空(语料缺字段)的行数。
    blank: usize,
}

/// 题库总题数。
fn count_question_rows(conn: &Connection) -> Result<usize, String> {
    conn.query_row("SELECT COUNT(*) FROM q", [], |r| r.get::<_, i64>(0))
        .map(|n| n as usize)
        .map_err(|e| format!("统计题数失败:{e}"))
}

/// 把 `q` 表的一行映射成 `PracticeQuestion`。
///
/// `question` / `answer` 两列在 schema 里**可空**
/// (`q` 表只有 `id` / `src` 是 `NOT NULL`,见 `exam-engine/src/index.rs` 的 `CREATE_Q`),
/// 所以用 `Option<String>` 取:NULL → 空串。
///
/// 旧实现用 `r.get::<_, String>(2)`,遇到 NULL 直接 `InvalidColumnType`,
/// 而上层 `rs.filter_map(|r| r.ok())` 把这行**静默丢掉** —— 用户只看到"题变少了"。
fn map_practice_question(r: &rusqlite::Row<'_>) -> rusqlite::Result<PracticeQuestion> {
    Ok(PracticeQuestion {
        id: r.get::<_, String>(0)?,
        src: r.get::<_, String>(1)?,
        stem: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
        correct: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
        // `q.type` 存的是 `QuestionType::as_str()`
        // ("single"/"multiple"/"judge"/"fill"/"unknown"),
        // 判题要按题型分语义,必须把它取出来。
        qtype: QuestionType::from_str_loose(
            r.get::<_, Option<String>>(4)?.as_deref().unwrap_or(""),
        ),
        // 选项文本是 JSON 数组;老库这一列是 NULL ⇒ 解析失败就当「没有选项」,
        // 由 UI 退回 A/B/C/D 字母(而不是让一整批题读不出来)。
        options: r
            .get::<_, Option<String>>(5)?
            .and_then(|raw| serde_json::from_str::<Vec<BankOption>>(&raw).ok())
            .unwrap_or_default(),
    })
}

/// 从题库取一批练习题:按 `(src, id)` **排序**,窗口起点 `offset`。
///
/// **读不出来的行不丢**:失败行数 + 首条原因都带回去,由 UI 告诉用户。
fn load_practice_batch(
    conn: &Connection,
    offset: usize,
    limit: usize,
) -> Result<PracticeBatch, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id, src, question, answer, type, options FROM q ORDER BY src, id LIMIT ?1 OFFSET ?2",
        )
        .map_err(|e| format!("prepare 失败:{e}"))?;
    let rows = stmt
        .query_map(
            rusqlite::params![limit as i64, offset as i64],
            map_practice_question,
        )
        .map_err(|e| format!("查询失败:{e}"))?;

    let mut questions = Vec::new();
    let mut failed = 0usize;
    let mut first_error = String::new();
    let mut blank = 0usize;
    for r in rows {
        match r {
            Ok(q) => {
                if q.stem.trim().is_empty() {
                    blank += 1;
                }
                questions.push(q);
            }
            Err(e) => {
                failed += 1;
                if first_error.is_empty() {
                    first_error = e.to_string();
                }
            }
        }
    }
    Ok(PracticeBatch {
        questions,
        failed,
        first_error,
        blank,
    })
}

/// 答错时的提示文案(纯函数,可单测)。
///
/// `wrong_book` 是**错题本写入的结果**。
/// 旧实现 `let _ = state.wrong_book.add(...)` 把 `Result` 直接扔掉 ——
/// 写失败时题被判了错却**没进错题本**,而 UI 一个字都不说。
/// 这里把失败**说出来**。
pub(crate) fn wrong_answer_message(
    correct: &str,
    pick: &str,
    wrong_book: Result<(), String>,
) -> String {
    let mut msg = format!("✗ 答错 (你答 {pick}, 正确 {correct})");
    if let Err(e) = wrong_book {
        msg.push_str(&format!(" — 错题本写入失败:{e}"));
    }
    msg
}

/// 练习页的可变状态(打包成结构体,免得 `load_batch` 挂一长串 signal 参数)。
#[derive(Clone, Copy)]
struct PracticeUi {
    questions: Signal<Vec<PracticeQuestion>>,
    /// 当前是批次里的**第几页**(每页 `PRACTICE_PAGE_SIZE` 道题)。
    page: Signal<usize>,
    /// 每道题各自选了哪个选项:**题目 id → 选项 key**。
    ///
    /// 此前是「当前这一题选了什么」(单个 `Option<String>`)—— 一页一道题时够用,
    /// 一页多道题就不够了(每题要各选各的,翻页回来还得保留)。
    picked: Signal<HashMap<String, String>>,
    /// 最近一次判分的结果:**题目 id → 对/错**(用于在题号旁显示 ✓/✗)。
    graded: Signal<HashMap<String, bool>>,
    score: Signal<(usize, usize)>,
    total: Signal<usize>,
    offset: Signal<usize>,
    last_action: Signal<Option<String>>,
}

impl PracticeUi {
    /// 题库总题数(读 signal)。
    fn total(&self) -> usize {
        *self.total.read()
    }

    /// 当前批次在题库里的起始偏移。
    fn offset(&self) -> usize {
        *self.offset.read()
    }

    /// 当前是批次里的第几页。
    fn page(&self) -> usize {
        *self.page.read()
    }

    /// (答对, 已判分) —— 已判分的题数只统计**已作答**的。
    fn score(&self) -> (usize, usize) {
        *self.score.read()
    }
}

/// 本页的题目区间(闭区间下标 `[start, end)`)。
///
/// 越界时收敛到批次末尾 —— 最后一页可能不足 5 道。
fn page_bounds(total_in_batch: usize, page: usize) -> (usize, usize) {
    if total_in_batch == 0 {
        return (0, 0);
    }
    let start = (page * PRACTICE_PAGE_SIZE).min(total_in_batch);
    let end = (start + PRACTICE_PAGE_SIZE).min(total_in_batch);
    (start, end)
}

/// 判一页:返回 (对, 参与判分的题数, 该进错题本的 (题, 用户答案))。
///
/// **只判已作答的题** —— 没选的题不算错(用户可能只做了一部分就提交)。
fn grade_page(
    qs: &[PracticeQuestion],
    picked: &HashMap<String, String>,
) -> (usize, usize, Vec<(PracticeQuestion, String)>) {
    let mut right = 0usize;
    let mut total = 0usize;
    let mut wrong = Vec::new();
    for q in qs {
        let Some(pick) = picked.get(&q.id) else {
            continue;
        };
        total += 1;
        if is_correct(&q.correct, pick, &q.qtype) {
            right += 1;
        } else {
            wrong.push((q.clone(), pick.clone()));
        }
    }
    (right, total, wrong)
}

/// 本页每道题的判定标记:**题目 id → 对/错**(题号旁显示 ✓/✗ 用)。
///
/// **只给已作答的题打标**:在 `wrong_ids` 里的打 `false`(✗),其余已作答的打 `true`(✓)。
///
/// ⚠ **为什么是单独一个纯函数**:旧实现在 `submit_page` 里分**两轮**写这个 map ——
/// 第一轮给答错的题打 `false`,第二轮给**每一道已作答的题**打 `true`,把 `false`
/// **覆盖**掉了。于是页面上**每一道已答题都显示「✓ 答对」**(分数倒是对的,
/// 于是屏幕自相矛盾:分数说 0/1,题号旁却全是 ✓)。
///
/// 一轮算完就没有「覆盖」这回事了 —— 这类 bug 是结构性的,不该靠记得加 `or_insert`
/// 来防。见 R-061 F1。
fn page_marks(
    questions: &[PracticeQuestion],
    picked: &HashMap<String, String>,
    wrong_ids: &HashSet<String>,
) -> HashMap<String, bool> {
    questions
        .iter()
        .filter(|q| picked.contains_key(&q.id))
        .map(|q| (q.id.clone(), !wrong_ids.contains(&q.id)))
        .collect()
}

/// 提交本页:判分 + 错题入库 + 翻到下一页。
///
/// 按钮和 Enter 键共用它 —— 按钮上写着「(Enter)」,那就得真的能按。
fn submit_page(state: &AppState, mut ui: PracticeUi) {
    let qs = ui.questions.read().clone();
    let (start, end) = page_bounds(qs.len(), ui.page());
    let (r, t, wrong) = grade_page(&qs[start..end], &ui.picked.read().clone());
    let (mut sr, mut st) = ui.score();
    sr += r;
    st += t;
    let mut msg = format!("本页 {r}/{t} 正确");
    // 答错的题 id —— 先收集出来,`page_marks` 要用它区分「✓」和「✗」。
    let wrong_ids: HashSet<String> = wrong.iter().map(|(q, _)| q.id.clone()).collect();
    for (q, pick) in wrong {
        // 错题本写失败要**说出来**(L6c)—— 旧实现 `let _ = ...` 把错误吞了,
        // 用户以为进错题本了,其实没有。
        let wb = state.wrong_book.add(&q.id, &q.src, &q.stem, &pick);
        msg.push_str(&format!(
            "; {}",
            wrong_answer_message(&q.correct, &pick, wb)
        ));
    }
    ui.graded
        .write()
        .extend(page_marks(&qs[start..end], &ui.picked.read(), &wrong_ids));
    ui.score.set((sr, st));
    ui.last_action.set(Some(msg));
    // 翻到下一页;本页已是最后一张就停在原地。
    if end < qs.len() {
        ui.page.set(ui.page() + 1);
    }
}

/// 载入一批练习题并更新 UI 状态(UI 线程调用)。
fn load_batch(state: &AppState, offset: usize, mut ui: PracticeUi) {
    let guard = match state.conn() {
        Ok(g) => g,
        Err(e) => {
            ui.last_action.set(Some(format!("DB 锁失败:{e}")));
            return;
        }
    };
    let Some(conn) = guard.as_ref() else {
        ui.last_action.set(Some("DB 未就绪".into()));
        return;
    };
    let total = match count_question_rows(conn) {
        Ok(n) => n,
        Err(e) => {
            ui.last_action.set(Some(e));
            return;
        }
    };
    match load_practice_batch(conn, offset, PRACTICE_BATCH) {
        Ok(batch) => {
            let n = batch.questions.len();
            let mut msg = if n == 0 {
                "题库为空".to_string()
            } else {
                format!(
                    "加载 {n} 题(第 {}-{} / 共 {total} 题)",
                    offset + 1,
                    offset + n
                )
            };
            if batch.failed > 0 {
                msg.push_str(&format!(
                    " · ⚠ {} 行读取失败:{}",
                    batch.failed, batch.first_error
                ));
            }
            if batch.blank > 0 {
                msg.push_str(&format!(" · ⚠ {} 题题干为空", batch.blank));
            }
            ui.questions.set(batch.questions);
            ui.total.set(total);
            ui.offset.set(offset);
            ui.page.set(0);
            ui.picked.set(HashMap::new());
            ui.graded.set(HashMap::new());
            ui.score.set((0, 0));
            ui.last_action.set(Some(msg));
        }
        Err(e) => ui.last_action.set(Some(e)),
    }
}

#[component]
pub fn PracticePage() -> Element {
    let state = use_context::<AppState>();
    let questions: Signal<Vec<PracticeQuestion>> = use_signal(Vec::new);
    let page: Signal<usize> = use_signal(|| 0usize);
    let mut picked: Signal<HashMap<String, String>> = use_signal(HashMap::new);
    let graded: Signal<HashMap<String, bool>> = use_signal(HashMap::new);
    let score: Signal<(usize, usize)> = use_signal(|| (0usize, 0usize));
    let mut exit = use_signal(|| false);
    let last_action = use_signal(|| Option::<String>::None);
    // 批次窗口:L6 —— 题目有序、可翻页,不再是固定的前 20 题。
    let total: Signal<usize> = use_signal(|| 0usize);
    let offset: Signal<usize> = use_signal(|| 0usize);

    let ui = PracticeUi {
        questions,
        page,
        picked,
        graded,
        score,
        total,
        offset,
        last_action,
    };

    // 本页区间与已作答数 —— 一页 `PRACTICE_PAGE_SIZE` 道题(用户要求:一页 5 道)。
    let (page_start, page_end) = page_bounds(questions.read().len(), page());
    let page_len = page_end.saturating_sub(page_start);
    let answered = {
        let picks = picked.read();
        questions.read()[page_start..page_end]
            .iter()
            .filter(|q| picks.contains_key(&q.id))
            .count()
    };

    rsx! {
        main {
            id: "main",
            style: "max-width:760px; margin:0 auto; padding:24px 16px;",
            // Enter = 提交本页(按钮上写着 "(Enter)",就得真的能按)。
            // 事件从 router 的容器冒泡过来(那边有 autofocus + tabindex)。
            onkeydown: {
                let state = state.clone();
                move |e: Event<KeyboardData>| {
                    if e.key() == Key::Enter {
                        submit_page(&state, ui);
                    }
                }
            },
            div {
                style: "display:flex; align-items:center; gap:8px; margin-bottom:16px;",
                button {
                    onclick: {
                        let state = state.clone();
                        move |_| {
                            exit.set(false);
                            // 每次「加载题目」换一个随机窗口 —— 题目不再每次都一样。
                            let off = batch_offset(ui.total(), PRACTICE_BATCH, batch_seed());
                            load_batch(&state, off, ui);
                        }
                    },
                    class: "primary",
                    "加载题目"
                }
                button {
                    onclick: {
                        let state = state.clone();
                        move |_| {
                            // 「下一组」:沿窗口往后走,走到末尾绕回 0 —— 整个题库都能练到。
                            let off = next_offset(ui.offset(), PRACTICE_BATCH, ui.total());
                            load_batch(&state, off, ui);
                        }
                    },
                    disabled: "{ui.total() == 0}",
                    "下一组"
                }
                span { style: "color:var(--muted);",
                    if !questions.read().is_empty() {
                        "进度 第 {page_start + 1}-{page_end}/{questions.read().len()} 题 得分 {score().0}/{score().1}"
                    } else {
                        "未加载"
                    }
                }
                span { style: "color:var(--muted); font-size:12px;",
                    if ui.total() > 0 {
                        "题库 {ui.total()} 题 · 本组 {ui.offset()+1}-{ui.offset()+questions.read().len()}"
                    } else {
                        ""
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
            } else if questions.read().is_empty() {
                p { style: "color:var(--muted);", "点「加载题目」开始练习。" }
            } else {
                // 一页 `PRACTICE_PAGE_SIZE` 道题(用户 2026-11-21 要求:一页 5 道,
                // 一题一题翻太慢)。批次仍是 20 道,页只是批次内的切分单位。
                div {
                    style: "display:flex; flex-direction:column; gap:16px;",
                    for (i, q) in questions.read()[page_start..page_end].iter().enumerate() {
                        {
                            let qid = q.id.clone();
                            let picked_now = picked.read().get(&q.id).cloned();
                            let verdict = graded.read().get(&q.id).copied();
                            rsx! {
                                div {
                                    key: "{q.id}",
                                    style: "border:1px solid var(--border); border-radius:8px; padding:16px; background:var(--card);",
                                    div {
                                        style: "display:flex; align-items:center; gap:8px; color:var(--muted); font-size:12px;",
                                        span { "第 {page_start + i + 1} 题 · {q.src} · {q.id}" }
                                        span { style: "flex:1;" }
                                        if let Some(ok) = verdict {
                                            span {
                                                style: if ok { "color:var(--success);" } else { "color:var(--danger);" },
                                                if ok { "✓ 答对" } else { "✗ 答错(正确答案 {q.correct})" }
                                            }
                                        }
                                    }
                                    h2 { style: "margin:8px 0;", "{q.stem}" }
                                    div {
                                        style: if q.options.is_empty() {
                                            "display:flex; gap:8px; margin-top:12px;"
                                        } else {
                                            "display:flex; flex-direction:column; gap:6px; margin-top:12px;"
                                        },
                                        if q.options.is_empty() {
                                            for opt in ["A", "B", "C", "D"] {
                                                {
                                                    let qid = qid.clone();
                                                    let k = opt.to_string();
                                                    rsx! {
                                                        button {
                                                            class: if picked_now == Some(k.clone()) { "primary" } else { "" },
                                                            onclick: move |_| { picked.write().insert(qid.clone(), k.clone()); },
                                                            "{k}"
                                                        }
                                                    }
                                                }
                                            }
                                        } else {
                                            for opt in q.options.iter() {
                                                {
                                                    let qid = qid.clone();
                                                    let key = opt.key.clone();
                                                    let text = opt.text.clone();
                                                    rsx! {
                                                        button {
                                                            class: if picked_now == Some(key.clone()) { "primary" } else { "" },
                                                            style: "text-align:left; white-space:normal; padding:8px 10px; line-height:1.5;",
                                                            onclick: move |_| { picked.write().insert(qid.clone(), key.clone()); },
                                                            "{key}. {text}"
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                // 提交本页:一次判本页里**已作答**的题(没作答的不算错)。
                div {
                    style: "display:flex; gap:12px; align-items:center; margin-top:16px;",
                    button {
                        class: "primary",
                        onclick: {
                            let state = state.clone();
                            move |_| submit_page(&state, ui)
                        },
                        disabled: answered == 0,
                        "提交本页 (Enter)"
                    }
                    span { style: "color:var(--muted); font-size:12px;",
                        "本页已作答 {answered}/{page_len} 题 · 第 {page_start + 1}-{page_end} 题 / 共 {questions.read().len()} 题"
                    }
                }
                if let Some(msg) = last_action() {
                    p {
                        style: if msg.starts_with("✓") {
                            "margin-top:12px; color:var(--success);"
                        } else if msg.starts_with("✗") || msg.contains("失败") {
                            "margin-top:12px; color:var(--danger);"
                        } else {
                            "margin-top:12px; color:var(--muted);"
                        },
                        "{msg}"
                    }
                }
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
    /// 题库里的**真实选项**(key + 文本)。
    ///
    /// 此前索引层没有这一列 ⇒ 练习页只能渲染写死的 A/B/C/D 字母,
    /// 而多选题的题干问的是「下列哪项**不包括**」—— 没有选项文本根本没法答
    /// (2026-11-21 用户截图)。
    options: Vec<BankOption>,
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

#[cfg(test)]
mod batch_tests {
    //! L6 / L6b / L6c:批次选择 + 不静默丢行 + 错题本写失败要说出来。

    use super::*;

    /// 建一个只含 `q` 表的内存库(结构与 `exam-engine/src/index.rs` 的 `CREATE_Q` 一致)。
    fn fixture_db() -> Connection {
        let conn = Connection::open_in_memory().expect("内存库");
        conn.execute_batch(
            "CREATE TABLE q (
                id          TEXT NOT NULL,
                num         INTEGER,
                type        TEXT,
                question    TEXT,
                nq          TEXT,
                nqstem      TEXT,
                answer      TEXT,
                answerText  TEXT,
                analysis    TEXT,
                src         TEXT NOT NULL,
                chapter     TEXT,
                options     TEXT,
                PRIMARY KEY (src, id)
            );",
        )
        .expect("建表");
        conn
    }

    fn insert(
        conn: &Connection,
        src: &str,
        id: &str,
        question: Option<&str>,
        answer: Option<&str>,
        qtype: Option<&str>,
    ) {
        conn.execute(
            "INSERT INTO q (id, type, question, answer, src) VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![id, qtype, question, answer, src],
        )
        .expect("插入");
    }

    /// 一页 5 道(用户要求):批次 20 道 ⇒ 4 页;最后不满一页时收敛。
    #[test]
    fn page_bounds_splits_a_batch_into_pages_of_five() {
        assert_eq!(PRACTICE_PAGE_SIZE, 5);
        assert_eq!(page_bounds(20, 0), (0, 5));
        assert_eq!(page_bounds(20, 1), (5, 10));
        assert_eq!(page_bounds(20, 3), (15, 20));
        // 最后一页不满
        assert_eq!(page_bounds(7, 1), (5, 7));
        // 页号越界(批次变短)不越界
        assert_eq!(page_bounds(7, 9), (7, 7));
        assert_eq!(page_bounds(0, 0), (0, 0));
    }

    /// 判一页:只判**已作答**的题;没作答的不算错。
    #[test]
    fn grade_page_only_counts_answered_questions() {
        let mk = |id: &str, correct: &str| PracticeQuestion {
            id: id.to_string(),
            src: "bankA".into(),
            stem: format!("题干 {id}"),
            correct: correct.to_string(),
            qtype: QuestionType::Single,
            options: vec![],
        };
        let qs = vec![mk("q1", "A"), mk("q2", "B"), mk("q3", "C")];
        let mut picked = HashMap::new();
        picked.insert("q1".to_string(), "A".to_string()); // 对
        picked.insert("q3".to_string(), "B".to_string()); // 错(q3 正确答案是 C)

        let (right, total, wrong) = grade_page(&qs, &picked);
        assert_eq!(total, 2, "只判已作答的 2 题(q2 没选不算错)");
        assert_eq!(right, 1);
        assert_eq!(wrong.len(), 1);
        assert_eq!(wrong[0].0.id, "q3");
        assert_eq!(wrong[0].1, "B");
    }

    /// 选项文本必须**一路带到 UI**(schema 5)。
    ///
    /// 此前索引层没有 options 列 ⇒ 练习页只能渲染写死的 A/B/C/D,
    /// 而多选题问的是「下列哪项**不包括**」—— 没有选项文本根本没法答。
    #[test]
    fn practice_batch_carries_the_option_texts() {
        let conn = fixture_db();
        conn.execute(
            "INSERT INTO q (id, type, question, answer, src, options) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params![
                "q-with-opts",
                "single",
                "下列哪项不包括",
                "C",
                "bankA",
                r#"[{"key":"A","text":"选项一"},{"key":"C","text":"选项三"}]"#
            ],
        )
        .expect("插入");
        let batch = load_practice_batch(&conn, 0, 20).expect("取题");
        assert_eq!(batch.questions.len(), 1);
        let opts = &batch.questions[0].options;
        assert_eq!(opts.len(), 2, "两个选项都该带出来");
        assert_eq!(opts[0].key, "A");
        assert_eq!(opts[0].text, "选项一");
        assert_eq!(opts[1].text, "选项三");
    }

    /// 老库(没有选项 / options 列是 NULL)不能把整批题读挂 ——
    /// 解析失败就当「没有选项」,UI 退回 A/B/C/D 字母。
    #[test]
    fn unparsable_options_fall_back_to_no_options() {
        let conn = fixture_db();
        conn.execute(
            "INSERT INTO q (id, type, question, answer, src, options) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params!["q-bad-opts", "single", "题干", "A", "bankA", "这不是 JSON"],
        )
        .expect("插入");
        let batch = load_practice_batch(&conn, 0, 20).expect("取题");
        assert_eq!(batch.questions.len(), 1, "选项坏了不该让整题读不出来");
        assert!(
            batch.questions[0].options.is_empty(),
            "选项解析失败 ⇒ 当作没有选项"
        );
    }

    /// L6:窗口起点必须落在合法范围内,而且**不同种子给出不同起点**
    /// —— 旧实现固定 `LIMIT 20`(无 OFFSET),每次都是同样的前 20 题。
    #[test]
    fn batch_offset_varies_and_stays_in_range() {
        let total = 1768usize;
        let mut seen = std::collections::HashSet::new();
        for seed in 0..50u64 {
            let off = batch_offset(total, PRACTICE_BATCH, seed);
            assert!(
                off + PRACTICE_BATCH <= total,
                "窗口越界: offset={off} total={total}"
            );
            seen.insert(off);
        }
        assert!(
            seen.len() > 1,
            "50 个种子只给出 {} 个起点 —— 题目还是每次都一样",
            seen.len()
        );
    }

    /// 题库装得下一批时,起点恒为 0(不用翻页)。
    #[test]
    fn batch_offset_is_zero_when_bank_fits_one_batch() {
        assert_eq!(batch_offset(10, PRACTICE_BATCH, 12345), 0);
        assert_eq!(batch_offset(PRACTICE_BATCH, PRACTICE_BATCH, 12345), 0);
        assert_eq!(batch_offset(0, PRACTICE_BATCH, 12345), 0);
    }

    /// L6:「下一组」要能一路走完整个题库,末尾绕回 0。
    #[test]
    fn next_offset_walks_the_whole_bank_and_wraps() {
        let (total, limit) = (100usize, 20usize);
        let mut off = 0usize;
        let mut visited = Vec::new();
        for _ in 0..5 {
            visited.push(off);
            off = next_offset(off, limit, total);
        }
        assert_eq!(visited, vec![0, 20, 40, 60, 80], "窗口必须一路往后走");
        assert_eq!(off, 0, "走到末尾要绕回 0 —— 否则用户永远练不到后面的题");
    }

    /// L6:取出来的必须是**第 offset 个窗口**,而且顺序稳定。
    ///
    /// 旧实现 `SELECT ... LIMIT 20`(无 ORDER BY / OFFSET)不管传什么 offset
    /// 都返回同样 20 行 → 这条用例在旧实现上必然红。
    #[test]
    fn load_practice_batch_returns_the_requested_ordered_window() {
        let conn = fixture_db();
        for i in 0..50 {
            insert(
                &conn,
                "bank",
                &format!("q{i:03}"),
                Some("题干"),
                Some("A"),
                Some("single"),
            );
        }
        let b = load_practice_batch(&conn, 20, 20).expect("加载");
        assert_eq!(b.questions.len(), 20);
        assert_eq!(b.questions[0].id, "q020", "窗口起点必须是第 20 题");
        assert_eq!(b.questions[19].id, "q039", "窗口末尾必须是第 39 题");
        assert_eq!(b.failed, 0);
        assert_eq!(b.blank, 0);
    }

    /// L6b:题干为 NULL 的行**不能被静默丢掉** —— 旧实现
    /// `rs.filter_map(|r| r.ok())` 会把它整个吞掉,用户只看到"题变少了"。
    #[test]
    fn null_stem_row_is_kept_and_reported() {
        let conn = fixture_db();
        insert(&conn, "bank", "q1", Some("题干"), Some("A"), Some("single"));
        insert(&conn, "bank", "q2", None, Some("A"), Some("single"));
        let b = load_practice_batch(&conn, 0, 20).expect("加载");
        assert_eq!(
            b.questions.len(),
            2,
            "题干为 NULL 的行不能被丢掉(旧实现会只剩 1 题)"
        );
        assert_eq!(b.blank, 1, "题干为空的行要能被用户看见");
    }

    /// L6b:列读不出来(类型对不上)的行要被**报出来**,不能静默吞掉。
    #[test]
    fn unreadable_row_is_counted_as_failure() {
        let conn = fixture_db();
        insert(&conn, "bank", "q1", Some("题干"), Some("A"), Some("single"));
        // `id` 列声明是 TEXT,但塞一个 BLOB 进去 —— SQLite 的 TEXT 亲和性不会转换 BLOB,
        // 于是 `r.get::<_, String>(0)` 报 InvalidColumnType(旧实现:整行被丢掉)。
        conn.execute(
            "INSERT INTO q (id, type, question, answer, src) VALUES (x'0102', 'single', '题干', 'A', 'bank')",
            [],
        )
        .expect("插入");
        let b = load_practice_batch(&conn, 0, 20).expect("加载");
        assert_eq!(b.questions.len(), 1, "读不出来的行不该顶替正常行");
        assert_eq!(b.failed, 1, "读不出来的行要报出来,不能静默吞掉");
        assert!(!b.first_error.is_empty(), "失败原因要带出来");
    }

    /// L6c:错题本写失败必须**说出来**。
    #[test]
    fn wrong_answer_message_surfaces_write_failure() {
        let ok = wrong_answer_message("A", "B", Ok(()));
        assert!(ok.contains("答错"), "{ok}");
        assert!(!ok.contains("错题本写入失败"), "写入成功时不该报错: {ok}");

        let bad = wrong_answer_message("A", "B", Err("磁盘满".into()));
        assert!(bad.contains("错题本写入失败"), "写入失败必须说出来: {bad}");
        assert!(bad.contains("磁盘满"), "失败原因要带出来: {bad}");
    }

    /// **回归(R-061 F1)**:答错的题不能被标成「✓ 答对」。
    ///
    /// 旧实现:`submit_page` 先给答错的题打 `false`,紧接着的第二个循环又给
    /// **每一道已作答的题**打 `true` —— 把 `false` 覆盖掉了。
    /// 结果:页面上**每一道已答题都显示「✓ 答对」**(分数倒是对的,
    /// 于是屏幕自相矛盾:分数说 0/1,题号旁却全是 ✓)。
    ///
    /// 之前没有测试盯着 `submit_page` 造 marks 的那段逻辑,所以这个 bug
    /// 一路活到了 2026-11-25 的穷举审计。
    #[test]
    fn a_wrong_answer_is_not_marked_as_correct() {
        let q = PracticeQuestion {
            id: "q1".to_string(),
            src: "bank".to_string(),
            stem: "题干".to_string(),
            correct: "A".to_string(),
            qtype: QuestionType::Single,
            options: vec![],
        };
        // 选了 B,标准答案是 A ⇒ 答错。
        let picked = HashMap::from([("q1".to_string(), "B".to_string())]);
        let wrong_ids = HashSet::from(["q1".to_string()]);
        let marks = page_marks(std::slice::from_ref(&q), &picked, &wrong_ids);
        assert_eq!(
            marks.get("q1"),
            Some(&false),
            "答错的题不能被标成「答对」—— 旧实现被第二个循环覆盖成了 true"
        );
    }

    /// 同上,**答对的**题必须标成 `true`(别把上一条修成「一律 false」)。
    #[test]
    fn a_right_answer_is_marked_as_correct() {
        let q = PracticeQuestion {
            id: "q1".to_string(),
            src: "bank".to_string(),
            stem: "题干".to_string(),
            correct: "A".to_string(),
            qtype: QuestionType::Single,
            options: vec![],
        };
        let picked = HashMap::from([("q1".to_string(), "A".to_string())]);
        let marks = page_marks(std::slice::from_ref(&q), &picked, &HashSet::new());
        assert_eq!(marks.get("q1"), Some(&true), "答对的题要标成「答对」");
    }

    /// **没作答**的题不该有标记(页面上不能给它画 ✓ 或 ✗)。
    #[test]
    fn an_unanswered_question_has_no_mark() {
        let q = PracticeQuestion {
            id: "q1".to_string(),
            src: "bank".to_string(),
            stem: "题干".to_string(),
            correct: "A".to_string(),
            qtype: QuestionType::Single,
            options: vec![],
        };
        let marks = page_marks(std::slice::from_ref(&q), &HashMap::new(), &HashSet::new());
        assert!(marks.is_empty(), "没作答的题不该被打标记: {marks:?}");
    }
}

#[cfg(test)]
mod ssr_tests {
    //! 用 dioxus-ssr 渲染 PracticePage → 关键结构断言。
    use super::*;
    use crate::ui::test_support::{fixture_state, render_page};

    /// Practice 页入口 —— 必须是**无捕获**的 `fn() -> Element` 才能配合
    /// `VirtualDom::new_with_props`(Dioxus 0.7 严格约束:只接无 capture 的
    /// fn pointer)。夹具与渲染机制住在 `ui::test_support`,只此一份(R-051)。
    fn page() -> Element {
        rsx! { PracticePage {} }
    }

    #[test]
    fn practice_page_has_load_and_next_buttons() {
        let html = render_page(page, fixture_state());
        assert!(html.contains("加载题目"), "「加载题目」按钮必须存在");
        assert!(html.contains("下一组"), "「下一组」按钮必须存在(L6:能翻页)");
        assert!(html.contains("未加载"), "空态提示必须存在");
    }
}

/// T11:判题纯函数 `is_correct` 的 property-based 测试。
///
/// R-019 的 47 条表驱动用例钉的是**已知输入**;这里钉的是**形状** ——
/// 「多选题的判定不受答案键的顺序 / 分隔符 / 空白影响」。
///
/// 为什么重要:多选答案是索引层 `answer_keys.join("/")` 拼出来的,
/// 而用户手上的写法跟它对不上是**常态**(`"A/B/C"` vs `"C、B、A"` vs `" A / B / C "`)。
/// 顺序一敏感,同样的答案就被判错 → 用户白背一遍;
/// 反过来(子集也算对)就是 R-019 修掉的那个「蒙中一个字母整题消失」。
#[cfg(test)]
mod prop_tests {
    use super::*;
    use proptest::prelude::*;

    /// 答案键取值域 —— 真语料里多选答案 100% 是单个 ASCII 字母(R-019 §2)。
    const KEYS: &[char] = &['A', 'B', 'C', 'D', 'E', 'F'];

    /// 判断题的「真」写法(R-019 §3.2)。
    const TRUE_SPELLINGS: &[&str] = &["a", "t", "true", "对", "正确"];
    /// 判断题的「假」写法(R-019 §3.2)。
    const FALSE_SPELLINGS: &[&str] = &["b", "f", "false", "错", "错误"];

    /// 一组**互不相同**的答案键(1..=4 个)。
    fn key_set() -> impl Strategy<Value = Vec<char>> {
        prop::collection::vec(prop::sample::select(KEYS), 1..=4).prop_map(|mut v| {
            v.sort_unstable();
            v.dedup();
            v
        })
    }

    /// 把键集合拼成某种写法(分隔符可换)。
    fn join(keys: &[char], sep: &str) -> String {
        keys.iter()
            .map(|c| c.to_string())
            .collect::<Vec<_>>()
            .join(sep)
    }

    proptest! {
    // 多选题:顺序 / 分隔符 / 空白都**不该**改变判定结果。
    #[test]
    fn multiple_verdict_is_invariant_under_order_and_whitespace(keys in key_set()) {
        let qtype = QuestionType::Multiple;
        let correct = join(&keys, "/");
        let mut reversed = keys.clone();
        reversed.reverse();

        let variants = [
            join(&keys, "/"),
            join(&keys, "、"),
            join(&reversed, "/"),
            join(&reversed, "、"),
            keys.iter()
                .map(|k| format!(" {k} "))
                .collect::<Vec<_>>()
                .join("/"),
            keys.iter()
                .map(|k| format!("\t{k}\n"))
                .collect::<Vec<_>>()
                .join("、"),
        ];
        for picked in variants {
            prop_assert!(
                is_correct(&correct, &picked, &qtype),
                "多选判定不该受顺序/分隔符/空白影响 (correct={correct:?} picked={picked:?})"
            );
        }
    }

    // 多选题:少一个键 / 多一个键 → **必须**判错。
    //
    // 这是「集合相等」的另一半:顺序无关 ≠ 子集也算对。
    // 旧实现是 `contains` —— `"A/B"` vs `"A"` 判对,蒙中一个字母整题从错题本消失。
    #[test]
    fn multiple_verdict_changes_when_a_key_is_missing_or_extra(keys in key_set()) {
        let qtype = QuestionType::Multiple;
        let correct = join(&keys, "/");

        if keys.len() > 1 {
            let missing = join(&keys[..keys.len() - 1], "/");
            prop_assert!(
                !is_correct(&correct, &missing, &qtype),
                "少选一个键必须判错 (correct={correct:?} picked={missing:?})"
            );
        }

        // 多一个键:从取值域里挑一个集合里没有的
        if let Some(extra_key) = KEYS.iter().copied().find(|k| !keys.contains(k)) {
            let mut more = keys.clone();
            more.push(extra_key);
            let extra = join(&more, "/");
            prop_assert!(
                !is_correct(&correct, &extra, &qtype),
                "多选一个键必须判错 (correct={correct:?} picked={extra:?})"
            );
        }
    }

    // 单选题:大小写 / 首尾空白不该改变判定结果;空选择必须判错。
    #[test]
    fn single_verdict_ignores_case_and_padding(key in prop::sample::select(KEYS)) {
        let correct = key.to_string();
        let lower = key.to_ascii_lowercase().to_string();
        let padded = format!("  {key}\t");

        prop_assert!(is_correct(&correct, &lower, &QuestionType::Single));
        prop_assert!(is_correct(&correct, &padded, &QuestionType::Single));
        prop_assert!(
            !is_correct(&correct, "", &QuestionType::Single),
            "空选择必须判错"
        );
    }

    // 判断题:「真」的多种写法互相等价,「假」的多种写法互相等价,两者不等。
    #[test]
    fn judge_verdict_is_invariant_over_truthy_spellings(
        t in prop::sample::select(TRUE_SPELLINGS),
        f in prop::sample::select(FALSE_SPELLINGS),
    ) {
        prop_assert!(is_correct(t, t, &QuestionType::Judge));
        let padded_true = format!(" {t} ");
        prop_assert!(is_correct(t, &padded_true, &QuestionType::Judge));
        prop_assert!(is_correct(f, f, &QuestionType::Judge));
        let padded_false = format!(" {f} ");
        prop_assert!(is_correct(f, &padded_false, &QuestionType::Judge));
        prop_assert!(
            !is_correct(t, f, &QuestionType::Judge),
            "真与假必须判错 (correct={:?} picked={:?})",
            &t,
            &f
        );
        prop_assert!(
            !is_correct(f, t, &QuestionType::Judge),
            "假与真必须判错 (correct={f:?} picked={t:?})"
        );
    }
    }
}
