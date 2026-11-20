//! Performance baselines **+ 可执行的 perf 预算门禁**。
//!
//! Run: `cargo bench --bench perf`
//!
//! Six benches lock the regression line:
//!   1. build_index         — IndexBuilder over banks + crawl fixtures
//!   2. search_fts          — FTS5 bm25 query (single CJK keyword)
//!   3. search_like         — LIKE fallback path (全表 `LIKE '%needle%'`)
//!   4. search_cards_fts    — card FTS5 query
//!   5. load_json_banks     — JsonBanksSource::load
//!   6. load_crawl_cards    — CrawlCardsSource::load (问答 split)
//!
//! **每个 bench 除了出数字,还过一道预算门禁**(阈值见
//! `exam_engine::perf_budget`,来源 `docs/reports/R-PERF.md`):
//! 实测耗时(P25)超上限 → 门禁判红 → **进程退出码 1**。
//!
//! 2026-11-04 审计 P2-6:此前这 6 个 bench **零断言**,R-PERF.md 的阈值只活在
//! Markdown 里 —— 一道永远不会触发的假门禁。
//!
//! **2026-11-13 审计 T2:两道假绿灯被封掉**
//!
//! 1. **CI 的缩放系数不能把阈值放大到门禁抓不住东西。**
//!    CI 上曾经设 `EXAM_PERF_BUDGET_SCALE=3` —— 28 ms 的 `build_index`
//!    阈值变成 84 ms,而门禁要抓的回归(`RETURNING` upsert,实测 P25
//!    **33.3 ms**)在 CI 上**会被放过去**(假绿灯)。
//!    现在缩放被 `perf_budget::MAX_SCALE`(=1.0)夹住:**阈值只许收紧,不许放宽**。
//!    门禁每跑一次还会**自检**:生效阈值还抓得住那个已知回归吗?
//!    (抓不住 → 门禁自己先失败,而不是绿着跑完。)
//! 2. **panic 必须变成失败,而不是「没测到」。**
//!    divan 0.1.21 在 `thread_pool.rs::broadcast_task` 里 `catch_unwind` 掉
//!    bench 的 panic 并把 catch 到的 `Err` **直接 drop** ——
//!    「没测到」绝不能当成「测过了」。
//!    `perf_budget::run_op` 自己接住 panic → 门禁记失败 → 退出码 1;
//!    `main` 还兜了一层 `catch_unwind(divan::main)` ——
//!    **不拿 divan 的内部实现当契约**。
//!
//! **三条不能省的规矩**(都是踩过的坑):
//!
//! 1. **不能在 bench 里 panic** —— 「测不到」不等于「通过了」。
//!    panic 一律经 `run_op` 变成一次明确的失败(见上)。
//! 2. **每个 bench 要自证测的是它名字声称的那条路径** —— 否则数字在,门禁也在,
//!    量的却是别的东西(旧 `search_like` 就是这么名不副实的:多字 CJK 查询会被
//!    FTS 的「按字 OR-join」抢先命中,LIKE 兜底根本没跑)。
//! 3. **判定用 P25,不用中位数** —— 机器繁忙时整个分布会平移(实测中位在
//!    18.8~30.4 ms 之间跳,差 60%),P25 几乎不动(±3%)。中位量的是「机器当下
//!    多忙」,P25 量的是「这份代码能跑多快」。详见 `perf_budget::GATE_QUANTILE`。

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, Once};
use std::time::Instant;

use divan::Bencher;
use exam_engine::perf_budget::{
    catches_known_regression, check, median, percentile, requested_scale_from_env, run_op,
    scale_from_env, PerfBudget, BUILD_INDEX, GATE_QUANTILE, LOAD_CRAWL_CARDS, LOAD_JSON_BANKS,
    SEARCH_CARDS_FTS, SEARCH_FTS, SEARCH_LIKE,
};
use exam_engine::source::crawl_cards::CrawlCardsSource;
use exam_engine::source::json_banks::JsonBanksSource;
use exam_engine::source::LoadResult;
use exam_engine::{
    open_readonly, search, search_cards, BuildStats, CardHit, IndexBuilder, MatchKind, SearchHit,
    SearchQuery, Source,
};
use tempfile::TempDir;

// -------- fixture builder --------

const BANK_QUESTION_COUNT: usize = 200;
const CARD_QUESTION_COUNT: usize = 200;
const CJK_BANK_TITLE: &str = "高频考点综合题";
const CJK_CARD_TITLE: &str = "考点解析-问答";

/// 专供 LIKE 兜底路径命中的那道题。
///
/// 题干里的 `、` 是关键:`norm()` 会把标点删掉 → `nq` 里是连续的 "AB";
/// 而 FTS 侧 unicode61 按标点断开 → 索引里只有 "A" "B" 两个 token,没有 "AB"。
/// 于是查 "AB" 时 **FTS 必然落空**(OR-join 的每个单字 token 都命中不了),
/// 才会真正走到 LIKE 兜底。
const LATIN_TOKEN_QUESTION: &str = "作业许可A、B的办理流程，下列说法正确的是";

fn write_bank_json(dir: &Path) {
    let banks = dir.join("banks");
    fs::create_dir_all(&banks).unwrap();
    let path = banks.join("demo.json");

    let mut questions = Vec::with_capacity(BANK_QUESTION_COUNT + 1);
    for i in 0..BANK_QUESTION_COUNT {
        questions.push(format!(
            r#"{{"id":"q{i:04}","type":"single","typeLabel":"单选","question":"高频考点 {i} 安全生产 高空作业 现场处置","options":[{{"key":"A","text":"正确"}},{{"key":"B","text":"错误"}},{{"key":"C","text":"不适用"}},{{"key":"D","text":"待定"}}],"answerKeys":["A"],"answerText":["正确"],"topic":"第{i}章 高空作业","srcBank":"综合维护"}}"#
        ));
    }
    // 多一道带 ASCII 标点的题(见 `LATIN_TOKEN_QUESTION` 的注释)。
    questions.push(format!(
        r#"{{"id":"q-latin","type":"single","typeLabel":"单选","question":"{stem}","options":[{{"key":"A","text":"正确"}},{{"key":"B","text":"错误"}}],"answerKeys":["A"],"answerText":["正确"],"topic":"许可管理","srcBank":"综合维护"}}"#,
        stem = LATIN_TOKEN_QUESTION
    ));
    let body = questions.join(",\n");
    let file = format!(
        r#"{{"meta":{{"title":"{title}","sourceNote":"perf fixture","chapterCount":3}},"questions":[{body}]}}"#,
        title = CJK_BANK_TITLE
    );
    fs::write(&path, file).unwrap();
}

fn write_crawl_json(dir: &Path) {
    let crawl = dir.join("crawl");
    fs::create_dir_all(&crawl).unwrap();
    let path = crawl.join("demo-问答.json");

    let mut questions = Vec::with_capacity(CARD_QUESTION_COUNT);
    for i in 0..CARD_QUESTION_COUNT {
        questions.push(format!(
            r#"{{"chapter":"第{i}章 高空作业","num":{i},"page":null,"q":"高风险与特殊场景作业 {i} 是指什么？","a":"（一）高风险与特殊场景作业包括：高空作业 {i}、动火作业、受限空间作业。","_book":"中国电信综合维护及装维作业安全生产管理办法（试行）","_src":"语料库定义句","_tested":""}}"#
        ));
    }
    let body = questions.join(",\n");
    let file = format!(
        r#"{{"meta":{{"title":"{title}","sourceNote":"perf fixture"}},"questions":[{body}]}}"#,
        title = CJK_CARD_TITLE
    );
    fs::write(&path, file).unwrap();
}

struct Fixture {
    // `root` + `db_path` are leaked to 'static so they can be captured into
    // the `Send` closure passed to `bencher.bench(|| ...)`. The accompanying
    // TempDir is also leaked so the leaked paths stay valid for the whole
    // process. Bounded: benches only run during `cargo bench`.
    root: &'static Path,
    db_path: &'static Path,
    _tmp: &'static TempDir,
}

impl Fixture {
    fn new() -> Self {
        let tmp: &'static TempDir = Box::leak(Box::new(tempfile::tempdir().unwrap()));
        let root: &'static Path = Box::leak(tmp.path().to_path_buf().into_boxed_path());
        let db_path: &'static Path = Box::leak(root.join("index.sqlite").into_boxed_path());
        write_bank_json(root);
        write_crawl_json(root);
        Self {
            root,
            db_path,
            _tmp: tmp,
        }
    }

    /// 建好索引(供 search bench 的一次性准备)。
    fn build(&self) {
        let mut builder = IndexBuilder::open(self.db_path).unwrap();
        builder.rebuild(self.root).unwrap();
    }
}

// -------- 被测操作 --------
//
// bench 与门禁**共用同一组函数** —— 门禁量的是「和 bench 同一个操作」,
// 不是另写一份「差不多」的代码(否则门禁和数字各说各话,又是一道假门禁)。

fn op_build_index(fx: &Fixture) -> BuildStats {
    let mut builder = IndexBuilder::open(fx.db_path).unwrap();
    builder.rebuild(fx.root).unwrap()
}

/// `Connection` 是 `!Send`,不能跨 divan 的线程边界捕获 → 每次调用现开一条。
/// 开销 ~5 µs,相对查询本身(~1.5 ms)可忽略。
fn op_search(fx: &Fixture, q: &SearchQuery) -> Vec<SearchHit> {
    let conn = open_readonly(fx.db_path).unwrap();
    search(&conn, q).unwrap()
}

fn op_search_cards(fx: &Fixture, q: &SearchQuery) -> Vec<CardHit> {
    let conn = open_readonly(fx.db_path).unwrap();
    search_cards(&conn, q).unwrap()
}

fn op_load_json_banks(root: &Path) -> Vec<LoadResult> {
    JsonBanksSource.load(root).unwrap().results
}

fn op_load_crawl_cards(root: &Path) -> Vec<LoadResult> {
    CrawlCardsSource.load(root).unwrap().results
}

// -------- 门禁 --------

/// 门禁是否已失败。
///
/// **为什么不用 panic 当失败信号**:「panic」在 divan 里会被
/// `thread_pool.rs::broadcast_task` 的 `catch_unwind` 接住并把 `Err` 直接 drop
/// —— 「没测到」绝不能当成「测过了」。
/// 2026-11-13 实测:divan 0.1.21 自己会因为那个被 drop 的 panic 留下的空样本
/// 再 panic 一次(进程退出码 101)—— 但那是 divan 的**内部实现,不是契约**。
/// 门禁不把退出码外包给第三方库:panic 一律经 `perf_budget::run_op` 变成
/// 一次明确的失败,这里只记标志位,由 `main` 统一决定退出码。
static GATE_FAILED: AtomicBool = AtomicBool::new(false);

/// 已经报过的失败(同一句话只打一次)。
///
/// panic 会在**每一次采样**里重复触发 —— 不去重的话一次 panic 能刷几百行。
static REPORTED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// 门禁采样次数(奇数 → 取真中位)。
///
/// 51 而不是 21:`build_index` 一次 ~20 ms,多采几次只多花 ~1 s,
/// 换来的是中位数明显更稳(这台机器上 21 次采样的 run 间中位能差 ±20%)。
const GATE_SAMPLES: usize = 51;
/// 预热次数(不计入中位)。
const GATE_WARMUP: usize = 3;

/// 一次测量的结果 —— P25(判定用)+ 中位/min/max(诊断用)。
///
/// **判定用 P25 而不是中位**:机器繁忙时整个分布会平移(实测中位在
/// 18.8~30.4 ms 之间跳,差 60%),而 P25 几乎不动(±3%)。
/// 中位量的是「机器当下多忙」,P25 量的是「这份代码能跑多快」——
/// 后者才是回归检测要的量。理由与数据见 `exam_engine::perf_budget::GATE_QUANTILE`。
#[derive(Debug, Clone, Copy)]
struct Measurement {
    p25: f64,
    median: f64,
    min: f64,
    max: f64,
}

/// 实测耗时(ms)。
///
/// op panic → `None`:**测不到 ≠ 没超限** —— 门禁必须判失败。
fn measure_ms<T>(mut op: impl FnMut() -> T) -> Option<Measurement> {
    for _ in 0..GATE_WARMUP {
        match run_op(&mut op) {
            Ok(v) => {
                divan::black_box(v);
            }
            Err(e) => {
                fail(format!("预热阶段 op panic: {e}"));
                return None;
            }
        }
    }
    let mut samples = Vec::with_capacity(GATE_SAMPLES);
    for _ in 0..GATE_SAMPLES {
        let t0 = Instant::now();
        let r = run_op(&mut op);
        let elapsed = t0.elapsed().as_secs_f64() * 1000.0;
        match r {
            Ok(v) => {
                divan::black_box(v);
                samples.push(elapsed);
            }
            Err(e) => {
                fail(format!("采样阶段 op panic: {e}"));
                return None;
            }
        }
    }
    let mut sorted = samples.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).expect("耗时不会是 NaN"));
    Some(Measurement {
        p25: percentile(&samples, GATE_QUANTILE).expect("GATE_SAMPLES > 0 → 样本非空"),
        median: median(&samples).expect("GATE_SAMPLES > 0 → 样本非空"),
        min: sorted[0],
        max: sorted[sorted.len() - 1],
    })
}

/// 缩放系数在输出里的说明 —— 请求值被夹到上限时要看得出来。
fn scale_note(scale: f64) -> String {
    match requested_scale_from_env() {
        Some(requested) if (requested - scale).abs() > f64::EPSILON => {
            format!("scale {scale} —— 请求的 {requested} 被夹到上限 {scale}")
        }
        _ => format!("scale {scale}"),
    }
}

/// 对一次账:超限 → 记失败(不 panic,理由见 `GATE_FAILED`)。
///
/// `m` 是 `None` = 没测到(op panic)—— 已经在 `measure_ms` 里记过失败了。
fn gate(budget: &PerfBudget, m: Option<Measurement>) {
    let scale = scale_from_env();
    let effective = budget.effective(scale);

    // **门禁自检**:生效阈值还抓得住「已知回归版」吗?
    // 抓不住 → 门禁自己先失败(而不是绿着跑完)——
    // 一道抓不住自己要抓的回归的门禁,比没有门禁更坏。
    if !catches_known_regression(budget, effective.limit_ms) {
        fail(format!(
            "门禁自检失败:{} 的生效阈值 {:.3} ms 已经抓不住已知回归({:.3} ms)—— \
             这道门禁已经废了,别再想用缩放系数放宽它",
            budget.name,
            effective.limit_ms,
            budget.regression_ms.unwrap_or(f64::NAN)
        ));
        return;
    }

    let Some(m) = m else {
        // 没测到 —— 已经在 measure_ms 里记过失败了(不当成「没超限」)。
        return;
    };

    match check(&effective, m.p25) {
        Ok(()) => println!(
            "  ✓ perf gate {:<18} p25 {:>8.3} ms (median {:>8.3} / min {:>7.3} / max {:>8.3}) ≤ {:>8.3} ms ({})",
            effective.name, m.p25, m.median, m.min, m.max, effective.limit_ms, scale_note(scale)
        ),
        Err(e) => {
            eprintln!(
                "  ✗ perf gate {:<18} {e} (median {:.3} / min {:.3} / max {:.3})",
                e.name, m.median, m.min, m.max
            );
            GATE_FAILED.store(true, Ordering::Relaxed);
        }
    }
}

/// 记录一次失败(「bench 没测到它声称的路径 / fixture 变形 / op panic」类)。
///
/// 同一句话只打一次 —— panic 会在每次采样里重复触发。
fn fail(msg: impl std::fmt::Display) {
    let msg = msg.to_string();
    {
        let mut seen = REPORTED.lock().unwrap_or_else(|e| e.into_inner());
        if !seen.insert(msg.clone()) {
            // 已经报过同一句了 —— 只记标志位,不刷屏。
            GATE_FAILED.store(true, Ordering::Relaxed);
            return;
        }
    }
    eprintln!("  ✗ {msg}");
    GATE_FAILED.store(true, Ordering::Relaxed);
}

/// 跑一次被测 op —— panic 变成一次明确的失败(不当成「没超限」)。
fn op_or_fail<T>(what: &str, op: impl FnOnce() -> T) -> Option<T> {
    match run_op(op) {
        Ok(v) => Some(v),
        Err(e) => {
            fail(format!("{what}: {e}"));
            None
        }
    }
}

// -------- benches --------
// All benches run single-threaded (`threads = 1`) because rusqlite::Connection
// is `!Send` — sending it across divan's default thread pool triggers
// `RefCell<...> cannot be shared between threads safely`. Single-thread is
// also the realistic baseline: SQL is serialised under one writer anyway.
//
// `Once` 保证每个门禁**恰好跑一次** —— 不依赖 divan 内部调几次 bench 函数。

static BUILD_INDEX_GATE: Once = Once::new();
static SEARCH_FTS_GATE: Once = Once::new();
static SEARCH_LIKE_GATE: Once = Once::new();
static SEARCH_CARDS_FTS_GATE: Once = Once::new();
static LOAD_JSON_BANKS_GATE: Once = Once::new();
static LOAD_CRAWL_CARDS_GATE: Once = Once::new();

#[divan::bench(threads = 1)]
fn build_index(bencher: Bencher) {
    // 整个 bench 体包在 `run_op` 里:fixture 建不起来 / op panic 时,
    // 门禁要**记失败**并给出可读的原因,而不是让 divan 的内部机制
    // 决定进程怎么死(见文件头「2026-11-13 审计 T2」第 2 条)。
    let outcome = run_op(|| {
        let fx = Fixture::new();
        bencher.bench(|| divan::black_box(op_or_fail("build_index", || op_build_index(&fx))));
        BUILD_INDEX_GATE.call_once(|| {
            // 自证路径:这个 bench 必须真的建出了**完整的**索引 ——
            // 否则它量的和名字对不上。审计发现:`build_index` 是本文件里唯一
            // 不断言 `BuildStats` 的 bench,而 `index.rs` 只在「一个 bank 都没进来」
            // 时才判整体失败 ⇒ 索引空掉时 rebuild 反而**变快**,p25 从 ~20 ms 塌到
            // ~1 ms,门禁会刷绿(`✓ p25 1.023 ms ≤ 21.000 ms`)而索引里一道题都没有。
            let Some(stats) = op_or_fail("build_index 自证", || op_build_index(&fx)) else {
                return;
            };
            // 期望值直接来自 fixture:`write_bank_json` 写 BANK_QUESTION_COUNT + 1 道
            // (多一道带 ASCII 标点的题),`write_crawl_json` 写 CARD_QUESTION_COUNT 张卡,
            // 各一个 bank ⇒ 2 个 bank。
            let expected_questions = BANK_QUESTION_COUNT + 1;
            if stats.banks != 2
                || stats.questions != expected_questions
                || stats.cards != CARD_QUESTION_COUNT
                || stats.errors != 0
            {
                fail(format!(
                    "build_index 自证失败:期望 2 bank / {expected_questions} 题 / \
                     {CARD_QUESTION_COUNT} 卡 / 0 错误,实际 {} bank / {} 题 / {} 卡 / {} 错误",
                    stats.banks, stats.questions, stats.cards, stats.errors
                ));
            }
            gate(&BUILD_INDEX, measure_ms(|| op_build_index(&fx)));
        });
    });
    if let Err(e) = outcome {
        fail(format!("build_index bench panic: {e}"));
    }
}

#[divan::bench(threads = 1)]
fn search_fts(bencher: Bencher) {
    let outcome = run_op(|| {
        let fx = Fixture::new();
        // one-time build before timing starts
        fx.build();
        let q = SearchQuery::new("高空作业");
        bencher.bench(|| {
            // open conn per iteration — `Connection` is `!Send`, can't be captured
            // across divan's closure boundary. Cost is amortised: rusqlite open is
            // ~5 µs on macOS, dwarfed by FTS5 query itself (~hundreds of µs).
            divan::black_box(op_or_fail("search_fts", || op_search(&fx, &q)))
        });
        SEARCH_FTS_GATE.call_once(|| {
            // 自证路径:这个 bench 必须真的走 FTS —— 否则它量的和名字对不上。
            let Some(hits) = op_or_fail("search_fts 自证", || op_search(&fx, &q)) else {
                return;
            };
            if hits.is_empty() {
                fail("search_fts 没命中任何题 —— fixture 或索引坏了");
            } else if !hits.iter().all(|h| h.match_kind == MatchKind::Fts) {
                fail("search_fts 出现了非 FTS 命中 —— 这个 bench 量错了东西");
            }
            gate(&SEARCH_FTS, measure_ms(|| op_search(&fx, &q)));
        });
    });
    if let Err(e) = outcome {
        fail(format!("search_fts bench panic: {e}"));
    }
}

#[divan::bench(threads = 1)]
fn search_like(bencher: Bencher) {
    let outcome = run_op(|| {
        let fx = Fixture::new();
        fx.build();
        // LIKE 兜底路径专用查询:见 `LATIN_TOKEN_QUESTION` —— FTS 侧没有 "AB" token,
        // 查 "AB" 必然落到 LIKE 兜底。
        let q = SearchQuery::new("AB");
        bencher.bench(|| divan::black_box(op_or_fail("search_like", || op_search(&fx, &q))));
        SEARCH_LIKE_GATE.call_once(|| {
            // 自证路径:恰好命中那道带 'A、B' 的题,且 kind 是 Like。
            // (若 FTS 抢先命中,会返回一堆含 'A'/'B' 单字 token 的题,数量对不上。)
            let Some(hits) = op_or_fail("search_like 自证", || op_search(&fx, &q)) else {
                return;
            };
            if hits.len() != 1 {
                fail(format!(
                    "search_like 期望恰好 1 条 LIKE 兜底命中,实际 {} 条 —— 路径可能变了",
                    hits.len()
                ));
            } else if hits[0].match_kind != MatchKind::Like {
                fail("search_like 的命中不是 MatchKind::Like —— 路径可能变了");
            } else if !hits[0].question.contains("A、B") {
                fail("search_like 命中的不是那道带 'A、B' 的题 —— fixture 变了");
            }
            gate(&SEARCH_LIKE, measure_ms(|| op_search(&fx, &q)));
        });
    });
    if let Err(e) = outcome {
        fail(format!("search_like bench panic: {e}"));
    }
}

#[divan::bench(threads = 1)]
fn search_cards_fts(bencher: Bencher) {
    let outcome = run_op(|| {
        let fx = Fixture::new();
        fx.build();
        let q = SearchQuery::new("高风险");
        bencher.bench(|| {
            divan::black_box(op_or_fail("search_cards_fts", || op_search_cards(&fx, &q)))
        });
        SEARCH_CARDS_FTS_GATE.call_once(|| {
            let Some(hits) = op_or_fail("search_cards_fts 自证", || op_search_cards(&fx, &q))
            else {
                return;
            };
            if hits.is_empty() {
                fail("search_cards_fts 没命中任何卡片 —— fixture 或索引坏了");
            } else if !hits.iter().all(|h| h.match_kind == MatchKind::Fts) {
                fail("search_cards_fts 出现了非 FTS 命中 —— 这个 bench 量错了东西");
            }
            gate(&SEARCH_CARDS_FTS, measure_ms(|| op_search_cards(&fx, &q)));
        });
    });
    if let Err(e) = outcome {
        fail(format!("search_cards_fts bench panic: {e}"));
    }
}

#[divan::bench(threads = 1)]
fn load_json_banks(bencher: Bencher) {
    let outcome = run_op(|| {
        let fx = Fixture::new();
        bencher.bench(|| {
            divan::black_box(op_or_fail("load_json_banks", || {
                op_load_json_banks(fx.root)
            }))
        });
        LOAD_JSON_BANKS_GATE.call_once(|| {
            let Some(results) =
                op_or_fail("load_json_banks 自证", || op_load_json_banks(fx.root))
            else {
                return;
            };
            if results.is_empty() {
                fail("load_json_banks 没加载到任何 bank —— fixture 坏了");
            }
            gate(&LOAD_JSON_BANKS, measure_ms(|| op_load_json_banks(fx.root)));
        });
    });
    if let Err(e) = outcome {
        fail(format!("load_json_banks bench panic: {e}"));
    }
}

#[divan::bench(threads = 1)]
fn load_crawl_cards(bencher: Bencher) {
    let outcome = run_op(|| {
        let fx = Fixture::new();
        bencher.bench(|| {
            divan::black_box(op_or_fail("load_crawl_cards", || {
                op_load_crawl_cards(fx.root)
            }))
        });
        LOAD_CRAWL_CARDS_GATE.call_once(|| {
            let Some(results) =
                op_or_fail("load_crawl_cards 自证", || op_load_crawl_cards(fx.root))
            else {
                return;
            };
            if results.is_empty() {
                fail("load_crawl_cards 没加载到任何问答文件 —— fixture 坏了");
            }
            gate(
                &LOAD_CRAWL_CARDS,
                measure_ms(|| op_load_crawl_cards(fx.root)),
            );
        });
    });
    if let Err(e) = outcome {
        fail(format!("load_crawl_cards bench panic: {e}"));
    }
}

fn main() {
    // `divan::main()` 外面再兜一层 `catch_unwind`:divan 0.1.21 会
    // `catch_unwind` 掉 bench 里的 panic 并把 `Err` 直接 drop(见文件头
    // 「2026-11-13 审计 T2」第 2 条)。**不把「退出码非 0」外包给
    // 第三方库的内部实现** —— 这里显式兜底:任何漏网的 panic 都变成
    // 「门禁红 + 退出码 1」。
    let panicked = std::panic::catch_unwind(divan::main).is_err();
    if panicked {
        eprintln!("\nperf bench 期间发生了 panic —— 门禁未通过");
    }
    if panicked || GATE_FAILED.load(Ordering::Relaxed) {
        eprintln!("\nperf 预算门禁未通过(见上 ✗ 行) —— 退出码 1");
        std::process::exit(1);
    }
}
