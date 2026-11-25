//! Perf 预算门禁 —— 把 R-PERF.md 里的阈值变成**可执行的断言**。
//!
//! **背景(2026-11-04 审计 P2-6)**:`docs/reports/R-PERF.md` 写着
//! 「Perf 预算超过即触发 CI failure」,但阈值只活在 Markdown 里 ——
//! `crates/exam-engine/benches/perf.rs` 的 6 个 bench **零断言**。
//! 那是一道**永远不会触发**的假门禁:阈值和代码之间没有连线。
//!
//! **修法**:阈值收进代码(本模块),`benches/perf.rs` 每个 bench 跑完
//! 用实测耗时(P25,见 [`GATE_QUANTILE`])对一次账,超限 → 记失败 → `cargo bench` 退出码 1。
//!
//! **阈值来源**:`docs/reports/R-PERF.md` §「Perf 预算(发版前 gate)」表
//! (2026-10-04 在 macOS 24.6.0 / Apple Silicon 上实测 + 2026-11-04 按 P25 重新标定)。
//! 文档里的表是**说明**,本模块的常量才是**单一真相来源** ——
//! 两边不一致时以本模块为准(改了阈值要同步改文档)。
//!
//! **共享 runner 的伸缩**:`EXAM_PERF_BUDGET_SCALE` 环境变量统一缩放阈值。
//! 绝对耗时是硬件相关的 —— GitHub 共享 runner 比开发机慢 2~3 倍,
//! 直接用开发机阈值会**必然**误红。缩放系数让 CI 能按 runner 调档,
//! 而门禁本身的判定逻辑一点没变(仍然是「超过即红」)。
//!
//! ---
//!
//! **2026-11-13 审计 T2:两道假绿灯被封掉**
//!
//! 1. **缩放系数不许把阈值放大到门禁抓不住东西。**
//!    CI 上曾经设 `EXAM_PERF_BUDGET_SCALE=3` —— 28 ms 的 `build_index`
//!    阈值变成 **84 ms**,而这道门禁要抓的回归(`RETURNING` upsert,
//!    实测 P25 **33.3 ms**)**被放过去了**(2026-11-13 复现:注入同样
//!    的变慢后,CI 配置下门禁是**绿的**)。现在缩放被 [`MAX_SCALE`] 夹住:
//!    **阈值只许收紧,不许放宽** —— 详见 [`MAX_SCALE`] 的注释。
//! 2. **panic 必须变成失败,而不是「没测到」。**
//!    divan 0.1.21 在 `thread_pool.rs::broadcast_task` 里 `catch_unwind`
//!    掉 bench 的 panic 并把 catch 到的 `Err` **直接 drop** ——
//!    「没测到」绝不能当成「测过了」。[`run_op`] 自己接住 panic,
//!    门禁记失败 → 进程退出码 1;`benches/perf.rs` 的 `main` 还兜了
//!    一层 `catch_unwind(divan::main)`(不拿 divan 的内部实现当契约)。

use thiserror::Error;

/// 单项 perf 预算。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PerfBudget {
    /// 指标名 —— 与 R-PERF.md 预算表的行名一致。
    pub name: &'static str,
    /// 容忍上限(毫秒)。
    pub limit_ms: f64,
    /// **已知回归版**(同一 op 的坏实现)的实测 P25 —— 门禁要抓的就是它。
    ///
    /// 2026-11-04 实测(R-PERF.md):修复后 P25 22.0 ms,写回 `RETURNING`
    /// 的回归版 **33.3 ms**,阈值 28 ms 卡在两者中间。
    /// 生效阈值必须**低于**这个值 —— 否则门禁就抓不住它了
    /// (见 [`catches_known_regression`])。`None` = 没有已知的回归参照。
    pub regression_ms: Option<f64>,
    /// 这项指标的**保护**是不是由**比值判据**承担(而不是绝对阈值)?
    ///
    /// `build_index` 是:它的绝对阈值是**量级**级别的粗网(慢机器上要放宽,
    /// 否则共享 runner 误红),抓「已知回归」靠的是
    /// **比值**(生产路径 vs `RETURNING` 对照变体,同一轮同机量 —— 机器无关)。
    ///
    /// `true` 时,[`catches_known_regression`] 改为检查「比值上限 < 1.0」
    /// —— 即比值**能**区分「完全退化成慢变体」;运行时是否真退化,
    /// 由 `benches/perf.rs::ratio_gate` 量出来判。
    pub ratio_protected: bool,
}

impl PerfBudget {
    /// 按系数缩放阈值(**不夹紧** —— 想夹请用 [`PerfBudget::effective`]*)。
    pub fn scaled(self, scale: f64) -> Self {
        PerfBudget {
            name: self.name,
            limit_ms: self.limit_ms * scale,
            regression_ms: self.regression_ms,
            ratio_protected: self.ratio_protected,
        }
    }

    /// 缩放后的**生效阈值**(毫秒)—— 缩放已被 [`clamp_scale`] 夹住。
    pub fn effective_limit_ms(&self, scale: f64) -> f64 {
        self.limit_ms * clamp_scale(scale)
    }

    /// 生效阈值 = 阈值 × 环境缩放(只许收紧)× 机器速度系数(按硬件放宽)。
    ///
    /// **两个系数是不同性质的东西,不能合成一个**:
    ///
    /// | 系数 | 来源 | 方向 | 上限 | 为什么 |
    /// |---|---|---|---|---|
    /// | 环境缩放 `scale` | `EXAM_PERF_BUDGET_SCALE` | **只许收紧** | [`MAX_SCALE`] = 1.0 | 人为把阈值放大 = 放走回归 = 假绿灯(2026-11-13 审计 T2) |
    /// | 机器速度系数 `speed` | 同一轮里量出来的**对照变体**耗时 | 按硬件快慢 | [`MAX_SPEED_FACTOR`] = 4.0 | 慢机器上阈值不放宽 → 共享 runner 必误红 |
    ///
    /// 合成一个系数(`scale * speed`)是**错的**:[`clamp_scale`] 的上限 1.0 会把
    /// `speed > 1` 的部分整个夹掉 —— 也就是恰好把「慢机器」这个唯一需要放宽的
    /// 场景悄悄作废。
    pub fn effective_limit_ms_on(&self, scale: f64, speed: f64) -> f64 {
        self.limit_ms * clamp_scale(scale) * clamp_speed(speed)
    }

    /// 缩放后的生效预算 —— 直接喂给 [`check`]。
    pub fn effective(&self, scale: f64) -> PerfBudget {
        self.effective_on(scale, 1.0)
    }

    /// 生效预算 = 阈值 × 环境缩放 × 机器速度系数 —— 直接喂给 [`check`]。
    pub fn effective_on(&self, scale: f64, speed: f64) -> PerfBudget {
        PerfBudget {
            name: self.name,
            limit_ms: self.effective_limit_ms_on(scale, speed),
            regression_ms: self.regression_ms,
            ratio_protected: self.ratio_protected,
        }
    }
}

/// 预算超限。
#[derive(Debug, Clone, PartialEq, Error)]
#[error("perf 预算超限:{name} 实测 {measured_ms:.3} ms > 上限 {limit_ms:.3} ms")]
pub struct BudgetExceeded {
    pub name: &'static str,
    pub limit_ms: f64,
    pub measured_ms: f64,
}

/// 判定实测耗时是否在预算内。
///
/// 超限返回 `Err` —— 这就是「门禁能变红」的判定点。
pub fn check(budget: &PerfBudget, measured_ms: f64) -> Result<(), BudgetExceeded> {
    if measured_ms > budget.limit_ms {
        Err(BudgetExceeded {
            name: budget.name,
            limit_ms: budget.limit_ms,
            measured_ms,
        })
    } else {
        Ok(())
    }
}

/// 断言版:超限即 panic。
///
/// 注意:bench 里**不要**用这个 —— divan 会 `catch_unwind` 掉 bench 函数里的
/// panic 并**继续跑下一个 bench**,进程退出码仍是 0(见 `benches/perf.rs` 的注释)。
/// bench 用的是「记失败 + 退出码 1」,这个 panic 版留给纯 Rust 场景。
pub fn assert_within(budget: &PerfBudget, measured_ms: f64) {
    if let Err(e) = check(budget, measured_ms) {
        panic!("{e}");
    }
}

/// 门禁用的统计量:**P25**(25 分位)。
///
/// **为什么不是中位数**(2026-11-04 实测,这台机器上):
///
/// | 版本(file-backed,400 行 fixture) | 中位 | min |
/// |---|---|---|
/// | 修复后 | 18.8 / 21.2 / 21.8 ms | 16.6 / 16.7 / 17.4 ms |
/// | 回归版(`RETURNING`) | 31.5 / 32.7 / 32.8 ms | 29.4 / 29.9 / 30.0 ms |
///
/// 机器繁忙时**整个分布会平移**(某一轮的中位 30.4 ms,另一轮 18.8 ms,
/// 差 60%),而 min / 低分位几乎不动(±3%)。
/// 也就是说:中位量的是「这台机器当下的忙碌程度」,P25 量的是
/// 「这份代码在这台机器上**能跑多快**」—— 后者才是回归检测想要的量。
/// 换句话说:中位数会被邻居的 CPU 占用误伤,低分位不会。
///
/// **诚实的补充**:P25 只挡得住**批内**的个别慢样本。**批间**的负载漂移
/// (这台机器 load average 常年 3~4,邻居一忙整批都慢)任何统计量都挡不住 ——
/// 那部分余量靠**阈值本身留的 margin**(见各 `PerfBudget` 的标定注释)。
/// 换句话说:这道门禁抓的是 **≥1.3~1.4× 的回归**,不是 5% 的漂移。
pub const GATE_QUANTILE: f64 = 0.25;

/// 分位数(线性插值,同 numpy 默认)。`q` 取 0 → 最小值,1 → 最大值。
///
/// 空样本返回 `None`;`q` 不在 `[0, 1]` 内返回 `None`。
pub fn percentile(samples: &[f64], q: f64) -> Option<f64> {
    if samples.is_empty() || !(0.0..=1.0).contains(&q) {
        return None;
    }
    let mut sorted = samples.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    if sorted.len() == 1 {
        return Some(sorted[0]);
    }
    let pos = q * (sorted.len() - 1) as f64;
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    if lo == hi {
        return Some(sorted[lo]);
    }
    let frac = pos - lo as f64;
    Some(sorted[lo] + (sorted[hi] - sorted[lo]) * frac)
}

/// 中位数。空样本返回 `None`;偶数个样本取中间两个的均值。
pub fn median(samples: &[f64]) -> Option<f64> {
    if samples.is_empty() {
        return None;
    }
    let mut sorted = samples.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mid = sorted.len() / 2;
    if sorted.len() % 2 == 1 {
        Some(sorted[mid])
    } else {
        Some((sorted[mid - 1] + sorted[mid]) / 2.0)
    }
}

/// 解析缩放系数:非法 / 非正数 → 1.0(不缩放)。
///
/// 只负责「解析」;**夹紧**是 [`clamp_scale`] 的事(上限 [`MAX_SCALE`])。
pub fn parse_scale(raw: &str) -> f64 {
    match raw.trim().parse::<f64>() {
        Ok(v) if v.is_finite() && v > 0.0 => v,
        _ => 1.0,
    }
}

/// 缩放系数的上限 —— **1.0 = 阈值只许收紧,不许放宽**。
///
/// `EXAM_PERF_BUDGET_SCALE` 的本意是「换台更慢的机器时别误红」。
/// 但阈值一旦被放大,门禁就**抓不住它要抓的那个回归**了:
/// 28 ms 的 `build_index` 阈值 ×3 = **84 ms**,而 `RETURNING` 回归的
/// 实测 P25 是 **33.3 ms** —— 在 CI 上**放过去了**(2026-11-13 审计 T2 复现:
/// 注入同样的变慢,CI 配置下门禁是绿的)。
///
/// 一道抓不住自己要抓的回归的门禁,比没有门禁更坏 —— 它给人虚假的安全感。
/// 所以缩放**只允许收紧**:
/// - 机器更快 → 阈值可以调严(`EXAM_PERF_BUDGET_SCALE=0.5`);
/// - 机器更慢 → 阈值**不许放宽**。该做的是换一台标定过的 runner,
///   或者把门禁改成「同一台机器上跟基准比」(相对比较门禁),
///   **不是**把阈值放大到门禁抓不住东西。
///
/// [`BUILD_INDEX`] 之所以敢这么严,是因为它的阈值是**卡在两个实测值中间**
/// 标定出来的(修复后 22.0 ms / 回归版 33.3 ms / 阈值 28 ms)。
pub const MAX_SCALE: f64 = 1.0;

/// 机器速度系数的下限 —— 快机器上阈值自动收紧(更严)。
///
/// 下限取 0.5 而不是「不设限」:机器快出一倍时阈值收紧一半已经够了,
/// 再往下收会把「代码变快了」当成「回归」来报。
pub const MIN_SPEED_FACTOR: f64 = 0.5;

/// 机器速度系数的上限 —— 慢机器上阈值自动放宽(不误红)。
///
/// **4.0 是上限,不是「无上限」**:速度系数是**量出来的**,量错了(比如对照变体
/// 那一轮正好撞上磁盘抖动)就可能离谱。放宽到 4 倍已经足够覆盖「CI 共享 runner
/// 比开发机慢 3 倍」这种量级,再往上就是在给回归开后门。
pub const MAX_SPEED_FACTOR: f64 = 4.0;

/// 把机器速度系数夹进 [`MIN_SPEED_FACTOR`]..=[`MAX_SPEED_FACTOR`];
/// 非法 / 非正 / NaN → 1.0(不缩放)。
pub fn clamp_speed(speed: f64) -> f64 {
    if !speed.is_finite() || speed <= 0.0 {
        return 1.0;
    }
    speed.clamp(MIN_SPEED_FACTOR, MAX_SPEED_FACTOR)
}

/// 把缩放系数夹进允许区间:上限 [`MAX_SCALE`];非法 / 非正 / NaN → 1.0。
pub fn clamp_scale(scale: f64) -> f64 {
    if !scale.is_finite() || scale <= 0.0 {
        return 1.0;
    }
    scale.min(MAX_SCALE)
}

/// 从环境变量 `EXAM_PERF_BUDGET_SCALE` 读缩放系数 —— **夹到 [`MAX_SCALE`]**,缺省 1.0。
pub fn scale_from_env() -> f64 {
    std::env::var("EXAM_PERF_BUDGET_SCALE")
        .map(|raw| clamp_scale(parse_scale(&raw)))
        .unwrap_or(1.0)
}

/// 环境变量里**请求**的缩放系数(未夹紧)—— 只用来在输出里说明
/// 「请求被夹到了多少」。
pub fn requested_scale_from_env() -> Option<f64> {
    std::env::var("EXAM_PERF_BUDGET_SCALE")
        .ok()
        .map(|raw| parse_scale(&raw))
}

/// 门禁自检:这个生效阈值还抓得住「已知回归版」吗?
///
/// 抓不住 → 门禁**自己先失败**(而不是绿着跑完)——
/// 一道抓不住自己要抓的回归的门禁,比没有门禁更坏。
pub fn catches_known_regression(budget: &PerfBudget, effective_limit_ms: f64) -> bool {
    if budget.ratio_protected {
        // 保护由**比值判据**承担(见 `benches/perf.rs::ratio_gate`)——
        // 绝对阈值在这里只是量级级别的粗网,拿它跟已知回归比没有意义
        // (阈值要放宽才能容忍慢机器,而放宽了它就抓不住回归了)。
        // 自检能确认两件事:
        //  1. 比值上限 < 1.0 —— 比值**能**区分「完全退化成慢变体」;
        //  2. 标定出来的两个锚点自己就满足比值判据 —— 换机器重量常量时,
        //     如果新锚点的比值超过上限,门禁自检失败(而不是默默放过)。
        if MAX_RETURNING_RATIO >= 1.0 {
            return false;
        }
        return returning_ratio(BUILD_INDEX_FIXED_MS, BUILD_INDEX_REGRESSION_MS)
            <= MAX_RETURNING_RATIO;
    }
    match budget.regression_ms {
        Some(regression_ms) => effective_limit_ms < regression_ms,
        None => true,
    }
}

/// 被测操作 panic 了。
#[derive(Debug, Clone, PartialEq, Error)]
#[error("op panic: {message}")]
pub struct OpPanicked {
    pub message: String,
}

/// 跑一次被测操作 —— 把 panic 变成一个**能判定的错误**。
///
/// **为什么需要它**:divan 会 `catch_unwind` 掉 bench 里的 panic
/// (`thread_pool.rs::broadcast_task` 把 catch 到的 `Err` 直接 drop)。
/// 「没测到」绝不能当成「测过了」—— 门禁必须把 panic 记成**失败**。
///
/// (2026-11-13 实测:divan 0.1.21 自己也会因为那个 `None` 样本再 panic
/// 一次 → 进程退出码 101。但那是 divan 的**内部实现,不是契约** ——
/// 门禁不能把「退出码非 0」这件事外包给第三方库的实现细节。)
pub fn run_op<T>(op: impl FnOnce() -> T) -> Result<T, OpPanicked> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(op)) {
        Ok(v) => Ok(v),
        Err(payload) => Err(OpPanicked {
            // 注意 `&*payload` 而不是 `&payload`:后者会把 `Box<dyn Any + Send>`
            // **unsize** 成 Box 自己的 vtable,downcast 永远失败
            // (实测:panic!("boom") 的 payload 是 `&str`,不是 `Box<dyn Any>`)。
            message: panic_message(&*payload),
        }),
    }
}

/// 从 panic payload 里取出可读的文本。
fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic payload".to_string()
    }
}

// -------- 预算表 --------
//
// 与 `docs/reports/R-PERF.md` §「Perf 预算(发版前 gate)」一一对应。

/// `build_index` 的**已知回归版**(`RETURNING` upsert)实测 P25 ——
///
/// 门禁要抓的就是它(2026-11-04 实测,R-PERF.md)。生效阈值必须低于这个值,
/// 否则这道门禁在 CI 上就抓不住它了(2026-11-13 审计 T2 复现:
/// 阈值 ×3 = 84 ms > 33.3 ms → 回归版放过去 → 假绿灯)。
/// 实测(2026-11-16,rustc 1.99.1,macOS,同一 fixture / 同一 bench 上下文):
/// 回归版(upsert 写回 `RETURNING`)的 P25。
///
/// **这是机器相关的数字** —— 2026-11-04 在另一台机器上量到的是 33.3 ms,
/// 本机量到 24.622 ms(本机快约 1.3×)。换机器就得重量,否则阈值会失效。
///
/// ⚠ **2026-11-25(U7)起它多担一个职责**:它同时是**机器速度系数的基准** ——
/// `speed = 本机对照变体 P25 / 本常量`。所以它量的必须是
/// **对照变体(`RETURNING` 版 build)的 P25**,而且要和门禁运行时量的
/// 是**同一个统计量**(P25)、**同一份 fixture**、**同一个 bench 上下文**,
/// 否则速度系数是拿两个不同的东西相比。
///
/// 换机器时要重量的是**这一个**常量(它同时决定阈值标定和速度系数基准)。
pub const BUILD_INDEX_REGRESSION_MS: f64 = 24.622;

/// 实测(同上,2026-11-16):修复后(upsert + `SELECT rowid`)的 P25。
///
/// **绝对阈值必须落在这个值之上**(修复后的代码不该被误红);
/// 而「回归版的代码必须被判红」这条**不再由绝对阈值承担**
/// —— 2026-11-25(U7)起由**比值判据**承担(见 [`returning_ratio_ok`]):
/// `16.845 / 24.622 = 0.684 ≤ 0.85` ✓,退化成对照变体则 `= 1.0` ✗。
pub const BUILD_INDEX_FIXED_MS: f64 = 16.845;

/// 生产路径相对对照变体(`RETURNING`)的**比值**上限 —— 机器无关的回归判据。
///
/// 实测:2026-11-04 是 22.0/33.3 = 0.66;2026-11-16 是 16.8/24.6 = 0.68。
/// 上限取 0.85:离实测值有 25% 余量,而「退化成 RETURNING 变体」会给出 1.0 —— 判得红。
pub const MAX_RETURNING_RATIO: f64 = 0.85;

/// 生产路径相对对照变体(`RETURNING`)的耗时比 —— **机器无关**的判据。
///
/// **为什么是比值而不是绝对阈值**:绝对阈值是跟某台机器绑死的数。
/// 实测记录(同一个 fixture、同一套 bench):
///
/// | 阈值 | 开发机基线 | 已知回归(`RETURNING`) | 后果 |
/// |---|---|---|---|
/// | 28 ms(2026-11-04 标的) | 22.0 ms | 33.3 ms | **放走回归** —— 门禁绿的,回归过了 |
/// | 21.0 ms(2026-11-16 改的) | 16.8 ms | 24.6 ms | 抓得住,但 CI 共享 runner 只要比开发机慢 **1.25×** 就误红 |
///
/// 比值在两台机器上分别是 **0.66 / 0.68** —— 换机器也成立。
/// ⇒ 已知回归在任何机器上都会被抓住,且不依赖任何绝对数字。
pub fn returning_ratio(prod_ms: f64, control_ms: f64) -> f64 {
    // 测不到(非有限 / 非正)→ 无穷大 ⇒ 判红。「没测到」不算「没超限」。
    if !prod_ms.is_finite() || !control_ms.is_finite() || control_ms <= 0.0 || prod_ms <= 0.0 {
        return f64::INFINITY;
    }
    prod_ms / control_ms
}

/// 比值判据:比值超过 [`MAX_RETURNING_RATIO`] → 生产路径可能退化成对照变体了。
///
/// 这就是 `build_index` 现在**真正的**回归判据(绝对阈值退成量级级别的粗网)。
pub fn returning_ratio_ok(prod_ms: f64, control_ms: f64) -> bool {
    returning_ratio(prod_ms, control_ms) <= MAX_RETURNING_RATIO
}

/// `build_index` —— 200 题 + 200 问答 重建全索引。
///
/// **2026-11-25(U7)重新标定:21 ms → 35 ms,判据从「绝对阈值」换成「比值」。**
///
/// 标定的历史(同一 fixture、同一 bench 上下文):
///
/// | 版本 | 2026-11-04(另一台机器) | 2026-11-16(开发机) |
/// |---|---|---|
/// | 修复后(upsert + `SELECT rowid`) | 22.0 ms | 16.845 ms |
/// | 回归版(写回 `RETURNING`) | 33.3 ms | 24.622 ms |
/// | 当时的阈值 | 28 ms | 21 ms |
///
/// - **28 ms 落在回归版之上** → 注入历史回归后门禁**仍然是绿的**(实测 rc=0,
///   见 `docs/reports/R-022-perf-gate-bootstrap.md`)。那个 28 是**机器相关**的
///   绝对数字,换台更快的机器它就抓不住自己要抓的回归 —— 又一次「codified 但不可用」。
/// - **21 ms 落在两个实测锚点之间**(修复后余量 25%,回归版超限 15%)—— 抓得住,
///   但它把 CI 共享 runner 的容忍度从「慢 1.66×」压到了「**慢 1.25×**」,
///   而**没有人注意到**这件事。
///
/// 现在(2026-11-25):
///
/// - **绝对阈值 35 ms** —— 只负责抓**量级**级别的劣化(整条共享路径都变慢),
///   并由**机器速度系数**兜住慢机器(见 [`PerfBudget::effective_on`])。
/// - **比值判据**(`prod / RETURNING对照 ≤ 0.85`)—— 负责抓「已知回归」,
///   **机器无关**:两台机器上实测分别是 0.66 / 0.68。
///
/// 完整数据见 `docs/reports/R-PERF.md` §「门禁能抓住什么、抓不住什么」
/// 与 `docs/reports/R-057-perf-gate-machine-relative.md`。
pub const BUILD_INDEX: PerfBudget = PerfBudget {
    name: "build_index",
    // **35 ms 而不是 21 ms**:绝对阈值已经由「机器速度系数」兜住了慢机器,
    // 所以这里可以放宽 —— 已知回归由**比值判据**抓(见 `MAX_RETURNING_RATIO`),
    // 绝对阈值只负责抓**量级**级别的劣化(共享路径整体变慢)。
    // 2026-11-16 把这里压到 21 ms 时,顺手把 CI 的容忍度从 1.66× 压到了 1.25×
    // —— 共享 runner 只要比开发机慢 25% 就误红,而没人注意到。
    limit_ms: 35.0,
    // 已知回归版(`RETURNING` upsert)的实测 P25 —— 门禁要抓的就是它。
    // 抓它靠**比值判据**,不再靠「阈值 < 这个数」(阈值现在是 35 ms > 24.622 ms)。
    regression_ms: Some(BUILD_INDEX_REGRESSION_MS),
    // 保护由**比值判据**承担 ⇒ 门禁自检不再拿绝对阈值跟已知回归比
    // (见 `catches_known_regression`)。
    ratio_protected: true,
};
/// `search_fts` —— 单 CJK 关键词 bm25。
pub const SEARCH_FTS: PerfBudget = PerfBudget {
    name: "search_fts",
    limit_ms: 2.5,
    regression_ms: None,
    ratio_protected: false,
};
/// `search_like` —— LIKE 兜底路径(全表 `LIKE '%needle%'` 扫描)。
pub const SEARCH_LIKE: PerfBudget = PerfBudget {
    name: "search_like",
    limit_ms: 3.0,
    regression_ms: None,
    ratio_protected: false,
};
/// `search_cards_fts` —— card 表 FTS5。
///
/// 2026-11-04 新增:R-PERF 的预算表原本只覆盖 5 项,`search_cards_fts` 有 bench
/// 却没有阈值 —— 补一个同量级的上限(实测中位 1.375 ms → 上限 2.5 ms)。
pub const SEARCH_CARDS_FTS: PerfBudget = PerfBudget {
    name: "search_cards_fts",
    limit_ms: 2.5,
    regression_ms: None,
    ratio_protected: false,
};
/// `load_json_banks` —— JsonBanksSource parse + split。
///
/// **2026-11-04 重新标定:1.5 ms → 2.5 ms。**
/// 这是纯 CPU 的 serde_json 解析,在机器繁忙时波动很大:实测 P25 在
/// **0.91 ms ~ 1.76 ms** 之间(同一台机器、同一 fixture,只因邻居进程
/// 占了 CPU)。1.5 ms 的上限落在波动带中间 → 门禁会**误红**。
/// 2.5 ms 给最差观测值留 42% 余量,仍然能抓住 ≥1.4× 的回归。
pub const LOAD_JSON_BANKS: PerfBudget = PerfBudget {
    name: "load_json_banks",
    limit_ms: 2.5,
    regression_ms: None,
    ratio_protected: false,
};
/// `load_crawl_cards` —— CrawlCardsSource parse + split。
pub const LOAD_CRAWL_CARDS: PerfBudget = PerfBudget {
    name: "load_crawl_cards",
    limit_ms: 1.2,
    regression_ms: None,
    ratio_protected: false,
};

/// 全部预算(供自检 / 文档生成用)。
pub const ALL_BUDGETS: &[PerfBudget] = &[
    BUILD_INDEX,
    SEARCH_FTS,
    SEARCH_LIKE,
    SEARCH_CARDS_FTS,
    LOAD_JSON_BANKS,
    LOAD_CRAWL_CARDS,
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn gate_passes_when_median_within_limit() {
        let b = PerfBudget {
            name: "demo",
            limit_ms: 10.0,
            regression_ms: None,
            ratio_protected: false,
        };
        assert!(check(&b, 9.999).is_ok());
        // 恰好等于上限不算超限(门禁判「超过」,不是「达到」)。
        assert!(check(&b, 10.0).is_ok());
    }

    #[test]
    fn gate_fails_when_median_exceeds_limit() {
        // 这是「门禁能变红」的证据 —— 阈值不再是 Markdown 里的死文字。
        let b = PerfBudget {
            name: "demo",
            limit_ms: 10.0,
            regression_ms: None,
            ratio_protected: false,
        };
        let err = check(&b, 10.001).unwrap_err();
        assert_eq!(err.name, "demo");
        assert_eq!(err.limit_ms, 10.0);
        assert_eq!(err.measured_ms, 10.001);
        // 错误信息要能直接看懂超了多少。
        let msg = err.to_string();
        assert!(msg.contains("demo"), "{msg}");
        assert!(msg.contains("10.001"), "{msg}");
    }

    #[test]
    fn assert_within_panics_when_over_limit() {
        let b = PerfBudget {
            name: "demo",
            limit_ms: 1.0,
            regression_ms: None,
            ratio_protected: false,
        };
        let panicked = std::panic::catch_unwind(|| assert_within(&b, 2.0));
        assert!(panicked.is_err(), "超限必须 panic");
        let ok = std::panic::catch_unwind(|| assert_within(&b, 0.5));
        assert!(ok.is_ok(), "未超限不能 panic");
    }

    #[test]
    fn median_of_odd_count_is_the_middle_value() {
        assert_eq!(median(&[3.0, 1.0, 2.0]), Some(2.0));
    }

    #[test]
    fn median_of_even_count_averages_the_two_middle_values() {
        assert_eq!(median(&[4.0, 1.0, 3.0, 2.0]), Some(2.5));
    }

    #[test]
    fn median_of_empty_is_none() {
        assert_eq!(median(&[]), None);
    }

    #[test]
    fn parse_scale_rejects_garbage_and_non_positive() {
        assert_eq!(parse_scale("2.5"), 2.5);
        assert_eq!(parse_scale(" 3 "), 3.0);
        // 垃圾输入 / 非正数 / NaN / inf 一律退回 1.0(不缩放),
        // 不能让一个拼错的环境变量把门禁悄悄废掉。
        assert_eq!(parse_scale(""), 1.0);
        assert_eq!(parse_scale("abc"), 1.0);
        assert_eq!(parse_scale("0"), 1.0);
        assert_eq!(parse_scale("-1"), 1.0);
        assert_eq!(parse_scale("NaN"), 1.0);
        assert_eq!(parse_scale("inf"), 1.0);
    }

    #[test]
    fn scaled_budget_scales_only_the_limit() {
        let b = PerfBudget {
            name: "demo",
            limit_ms: 10.0,
            regression_ms: None,
            ratio_protected: false,
        };
        let s = b.scaled(2.0);
        assert_eq!(s.name, "demo");
        assert_eq!(s.limit_ms, 20.0);
    }

    #[test]
    fn every_budget_is_positive_and_uniquely_named() {
        let mut names = HashSet::new();
        for b in ALL_BUDGETS {
            assert!(b.limit_ms > 0.0, "{} 的阈值必须为正", b.name);
            assert!(names.insert(b.name), "预算名重复:{}", b.name);
        }
        assert_eq!(names.len(), ALL_BUDGETS.len());
    }

    #[test]
    fn all_budgets_gate_can_go_red() {
        // 逐项证明「阈值不是摆设」:把实测值设成阈值的 2 倍,必须判红。
        for b in ALL_BUDGETS {
            let over = b.limit_ms * 2.0;
            assert!(check(b, over).is_err(), "{} 超限却判绿 —— 门禁失效", b.name);
            assert!(check(b, b.limit_ms).is_ok(), "{} 边界值判红", b.name);
        }
    }

    // -------- 分位数 --------

    #[test]
    fn percentile_of_empty_is_none() {
        assert_eq!(percentile(&[], 0.25), None);
    }

    #[test]
    fn percentile_rejects_out_of_range_q() {
        assert_eq!(percentile(&[1.0, 2.0], -0.1), None);
        assert_eq!(percentile(&[1.0, 2.0], 1.1), None);
        assert_eq!(percentile(&[1.0, 2.0], f64::NAN), None);
    }

    #[test]
    fn percentile_endpoints_are_min_and_max() {
        let xs = [5.0, 1.0, 3.0, 2.0, 4.0];
        assert_eq!(percentile(&xs, 0.0), Some(1.0));
        assert_eq!(percentile(&xs, 1.0), Some(5.0));
    }

    #[test]
    fn percentile_interpolates_like_numpy() {
        // 5 个样本,q=0.25 → pos = 0.25 * 4 = 1.0 → 正好落在第 2 个样本上。
        let xs = [1.0, 2.0, 3.0, 4.0, 5.0];
        assert_eq!(percentile(&xs, 0.25), Some(2.0));
        // q=0.5 → pos = 2.0 → 中位数。
        assert_eq!(percentile(&xs, 0.5), Some(3.0));
        // q=0.3 → pos = 1.2 → 在 2.0 与 3.0 之间插值 20%。
        let p = percentile(&xs, 0.3).unwrap();
        assert!((p - 2.2).abs() < 1e-9, "实际 {p}");
    }

    #[test]
    fn percentile_is_robust_to_a_few_slow_samples() {
        // 这就是选 P25 而不是中位的理由:几个慢样本(机器被抢占)不该影响判定。
        let fast: Vec<f64> = (0..45).map(|i| 10.0 + i as f64 * 0.01).collect();
        let mut noisy = fast.clone();
        noisy.extend([100.0, 120.0, 90.0, 110.0, 95.0, 105.0]);
        let p25 = percentile(&noisy, GATE_QUANTILE).unwrap();
        assert!(p25 < 15.0, "P25 不该被几个慢样本带偏,实际 {p25}");
        // 中位会被带偏 —— 留着这条注释说明为什么不用中位。
        let med = median(&noisy).unwrap();
        assert!(
            med > p25,
            "中位({med})应高于 P25({p25})—— 这正是我们不用中位的原因"
        );
    }

    #[test]
    fn gate_quantile_is_in_range() {
        assert!((0.0..1.0).contains(&GATE_QUANTILE));
    }

    /// 门禁必须能抓住那类回归(实测数据,见 R-PERF.md / R-022 / R-057)。
    ///
    /// 同一台机器、同一 fixture、同一 bench 上下文:
    /// 修复后 P25 = [`BUILD_INDEX_FIXED_MS`],回归版(`RETURNING`)P25 = [`BUILD_INDEX_REGRESSION_MS`]。
    ///
    /// **2026-11-25(U7)起判据是「比值」不是「绝对阈值」**:
    /// 修复后 / 回归版的比值必须 ≤ [`MAX_RETURNING_RATIO`];
    /// 退化成回归版(比值 = 1.0)必须判红。绝对阈值(35 ms)只管量级级别的粗网。
    #[test]
    fn build_index_ratio_separates_fixed_from_regressed() {
        let fixed_p25 = BUILD_INDEX_FIXED_MS;
        let regressed_p25 = BUILD_INDEX_REGRESSION_MS;
        assert!(
            returning_ratio_ok(fixed_p25, regressed_p25),
            "修复后的代码不该被判红(比值 {:.3} > 上限 {MAX_RETURNING_RATIO})",
            returning_ratio(fixed_p25, regressed_p25)
        );
        // 退化成对照变体 → 比值 = 1.0 → 必须判红。
        assert!(
            !returning_ratio_ok(regressed_p25, regressed_p25),
            "回归版的代码必须被判红 —— 否则这道门禁又是个摆设"
        );
        // 绝对阈值这条腿:修好的代码不该被它误红。
        assert!(
            check(&BUILD_INDEX, fixed_p25).is_ok(),
            "修复后的代码不该被绝对阈值误红"
        );
    }

    /// 2026-11-13 审计 T2 的**新形态**(2026-11-25 U7 更新):
    /// **CI 的缩放系数既不能废掉绝对阈值,也不能影响比值判据。**
    ///
    /// - 绝对阈值这条腿:环境缩放被 [`MAX_SCALE`] = 1.0 夹住 —— 只许收紧,不许放宽
    ///   (CI 上曾经设 `EXAM_PERF_BUDGET_SCALE=3`,把 28 ms 的阈值变成 84 ms,
    ///   已知回归 33.3 ms **被放过去** —— 假绿灯)。
    /// - 比值这条腿:判据**根本没有缩放参数** —— 它比的是同一轮、同机、同 fixture
    ///   的两个变体,任何环境变量都动不了它。
    #[test]
    fn ci_scale_cannot_mask_the_returning_regression() {
        let regressed_p25 = BUILD_INDEX_REGRESSION_MS; // 回归版(`RETURNING`)实测 P25
                                                       // 腿一:绝对阈值没被环境变量放大。
        let ci_budget = BUILD_INDEX.effective(3.0);
        assert!(
            ci_budget.limit_ms <= BUILD_INDEX.limit_ms,
            "CI 的缩放把阈值放大到了 {} ms",
            ci_budget.limit_ms
        );
        // 腿二:比值判据与缩放无关 —— 退化成对照变体时比值 = 1.0,判红。
        assert!(
            !returning_ratio_ok(regressed_p25, regressed_p25),
            "CI 配置下,已知回归必须被判红"
        );
    }

    /// 缩放只许**收紧**阈值,不许**放宽** —— 放宽就等于把门禁废掉。
    #[test]
    fn scale_must_not_be_able_to_inflate_the_threshold() {
        for scale in [1.5_f64, 3.0, 10.0, 1000.0] {
            for b in ALL_BUDGETS {
                assert!(
                    b.effective_limit_ms(scale) <= b.limit_ms,
                    "{} 的阈值被缩放系数 {scale} 从 {} ms 放大到了 {} ms",
                    b.name,
                    b.limit_ms,
                    b.effective_limit_ms(scale)
                );
            }
        }
    }

    #[test]
    fn clamp_scale_caps_at_max_scale() {
        assert_eq!(clamp_scale(3.0), MAX_SCALE);
        assert_eq!(clamp_scale(1.0), 1.0);
        // 收紧是允许的(更快的机器可以把阈值调严)。
        assert_eq!(clamp_scale(0.5), 0.5);
        // 非法值退回 1.0(不缩放)—— 缩放坏了不该让门禁失效。
        assert_eq!(clamp_scale(0.0), 1.0);
        assert_eq!(clamp_scale(-1.0), 1.0);
        assert_eq!(clamp_scale(f64::NAN), 1.0);
        assert_eq!(clamp_scale(f64::INFINITY), 1.0);
    }

    #[test]
    fn scale_from_env_is_bounded_by_max_scale() {
        // 没有环境变量时是 1.0(不缩放)。
        // (环境变量本身是进程全局的,不在单测里改 —— 改用纯函数测。)
        assert_eq!(scale_from_env(), 1.0);
        assert_eq!(requested_scale_from_env(), None);
    }

    /// 阈值与锚点的关系 —— 换机器重量时,这条会挡住"只改一边"。
    ///
    /// **2026-11-25(U7)起**:绝对阈值只要求**高于修复后的实测值**
    /// (修好的代码不被误红);「回归版必须判红」由**比值判据**承担。
    #[test]
    fn build_index_budget_sits_above_the_fixed_anchor_and_the_ratio_holds() {
        // 绑到局部变量 —— 直接比常量会被 clippy 当成「常量断言」。
        let limit = BUILD_INDEX.limit_ms;
        let fixed = BUILD_INDEX_FIXED_MS;
        let regressed = BUILD_INDEX_REGRESSION_MS;
        assert!(
            limit > fixed,
            "阈值 {} ms 必须高于修复后的实测 P25 {} ms —— 否则修好的代码被误红",
            limit,
            fixed
        );
        assert!(
            returning_ratio_ok(fixed, regressed),
            "锚点的比值 {:.3} 超过上限 {MAX_RETURNING_RATIO} —— 比值判据抓不住已知回归",
            returning_ratio(fixed, regressed)
        );
    }

    /// 门禁自检:抓不住已知回归 → 门禁自己先失败。
    ///
    /// **2026-11-25(U7)**:两种保护方式,两种自检:
    /// - 比值保护(`build_index`):自检「比值上限 < 1.0」+「标定锚点自己满足比值判据」。
    /// - 阈值保护(其余):生效阈值必须低于已知回归的实测值。
    #[test]
    fn a_threshold_that_cannot_catch_the_known_regression_is_rejected() {
        // 比值保护:绝对阈值不再承担「抓回归」,自检看比值。
        assert!(catches_known_regression(
            &BUILD_INDEX,
            BUILD_INDEX.effective_limit_ms(1.0)
        ));
        // 阈值保护:生效阈值必须 < 已知回归。
        // 造一个「阈值 2.5 ms / 已知回归 5.0 ms」的预算:2.5 < 5.0 → 抓得住 ✓
        let mut guarded = SEARCH_FTS;
        guarded.regression_ms = Some(5.0);
        assert!(catches_known_regression(
            &guarded,
            guarded.effective_limit_ms(1.0)
        ));
        // 阈值被抬到 5.0 ms(= 已知回归)→ 抓不住 ✗
        assert!(!catches_known_regression(&guarded, 5.0));
        assert!(!catches_known_regression(&guarded, 84.0));
        // 没有已知回归参照的预算 → 无从判红,自检放行。
        assert!(catches_known_regression(
            &SEARCH_FTS,
            SEARCH_FTS.effective_limit_ms(1.0)
        ));
    }

    /// 每个有已知回归参照的预算,任何缩放下的生效阈值都必须抓得住那个回归。
    ///
    /// **2026-11-25(U7)**:比值保护的预算(`build_index`)不再由阈值承担这条 ——
    /// 它由**比值判据**承担,这里分开断言。
    #[test]
    fn every_effective_threshold_catches_its_known_regression() {
        for b in ALL_BUDGETS {
            let Some(regression_ms) = b.regression_ms else {
                continue;
            };
            if b.ratio_protected {
                // 比值保护:阈值这条腿只保证「修好的代码不被误红」,
                // 抓回归靠比值 —— 两头都断言。
                assert!(
                    check(b, BUILD_INDEX_FIXED_MS).is_ok(),
                    "{} 的绝对阈值把修好的代码判红了",
                    b.name
                );
                assert!(
                    returning_ratio_ok(BUILD_INDEX_FIXED_MS, regression_ms),
                    "{} 的锚点比值超过上限 —— 比值判据抓不住已知回归",
                    b.name
                );
                assert!(
                    !returning_ratio_ok(regression_ms, regression_ms),
                    "{} 退化成对照变体时比值判据必须判红",
                    b.name
                );
                continue;
            }
            for scale in [0.001, 0.5, 1.0, 3.0, 1000.0] {
                let effective = b.effective_limit_ms(scale);
                assert!(
                    check(&b.effective(scale), regression_ms).is_err(),
                    "{} 在缩放 {scale} 下(生效阈值 {effective} ms)放过了已知回归 \
                     {regression_ms} ms",
                    b.name
                );
            }
        }
    }

    /// **判据必须能变红** —— 「codified」不等于「有效」(2026-11-25 新增)。
    ///
    /// 2026-11-13 审计 T2 的教训:「门禁写了但抓不住东西」= 假门禁。
    /// 比值判据的「红」由**生产路径退化成对照变体**触发。
    /// 这条测试用**构造数据**证明判据会红;实跑的「红」见
    /// `docs/reports/R-057-perf-gate-machine-relative.md`。
    #[test]
    fn the_ratio_criterion_goes_red_when_production_degenerates() {
        // 退化成对照变体:prod 和 control 一样快 → 比值 1.0 → 判红。
        assert_eq!(returning_ratio(24.622, 24.622), 1.0);
        assert!(!returning_ratio_ok(24.622, 24.622));
        // 正常状态(实测锚点):比值 0.684 → 判绿。
        assert!(returning_ratio_ok(
            BUILD_INDEX_FIXED_MS,
            BUILD_INDEX_REGRESSION_MS
        ));
        // 「测不到」不能当「没超限」。
        assert!(!returning_ratio_ok(0.0, 24.622));
        assert!(!returning_ratio_ok(16.845, 0.0));
        assert!(!returning_ratio_ok(f64::NAN, 24.622));
    }

    /// 速度系数**只**补偿硬件快慢 —— 环境缩放**单独**用时永远不放大阈值。
    #[test]
    fn speed_factor_scales_the_threshold_but_stays_inside_its_cap() {
        let b = BUILD_INDEX;
        assert_eq!(b.effective_limit_ms_on(1.0, 1.0), b.limit_ms);
        // 慢机器 → 阈值放宽(共享 runner 不误红)。
        assert!(b.effective_limit_ms_on(1.0, 2.0) > b.limit_ms);
        // 快机器 → 阈值收紧(更严)。
        assert!(b.effective_limit_ms_on(1.0, 0.5) < b.limit_ms);
        // 上限:再慢也不超过 4 倍(给回归留门)。
        assert_eq!(
            b.effective_limit_ms_on(1.0, 1000.0),
            b.limit_ms * MAX_SPEED_FACTOR
        );
        // 环境缩放**单独**用时永远不放大阈值(2026-11-13 审计 T2 的老规矩)。
        for scale in [1.5_f64, 3.0, 10.0, 1000.0] {
            for budget in ALL_BUDGETS {
                assert!(
                    budget.effective_limit_ms_on(scale, 1.0) <= budget.limit_ms,
                    "{} 的阈值被环境缩放系数 {scale} 放大到了 {} ms",
                    budget.name,
                    budget.effective_limit_ms_on(scale, 1.0)
                );
            }
        }
    }

    #[test]
    fn clamp_speed_caps_at_max_and_rejects_garbage() {
        assert_eq!(clamp_speed(1.0), 1.0);
        assert_eq!(clamp_speed(1000.0), MAX_SPEED_FACTOR);
        assert_eq!(clamp_speed(0.001), MIN_SPEED_FACTOR);
        // 非法值退回 1.0(不缩放)—— 测速器坏了不该让门禁失效。
        assert_eq!(clamp_speed(0.0), 1.0);
        assert_eq!(clamp_speed(-1.0), 1.0);
        assert_eq!(clamp_speed(f64::NAN), 1.0);
        assert_eq!(clamp_speed(f64::INFINITY), 1.0);
    }

    /// `run_op` 把 panic 变成**可判定的错误** —— 「没测到」不能当「测过了」。
    #[test]
    fn run_op_turns_a_panic_into_an_error() {
        let ok = run_op(|| 42u32);
        assert_eq!(ok.unwrap(), 42);
        let err = run_op(|| -> u32 { panic!("boom") }).unwrap_err();
        assert!(err.message.contains("boom"), "{err}");
        // 非字符串 payload 也要有个能读的说法,不能 panic。
        let err = run_op(|| -> u32 { std::panic::panic_any(42u32) }).unwrap_err();
        assert!(!err.message.is_empty(), "{err}");
    }

    /// `load_json_banks` 的阈值必须扛得住机器繁忙时的 CPU 抢占,
    /// 同时仍然抓得住 ≥1.4× 的回归(实测波动带 0.91 ~ 1.76 ms)。
    #[test]
    fn load_json_banks_threshold_survives_contention() {
        assert!(
            check(&LOAD_JSON_BANKS, 1.76).is_ok(),
            "机器繁忙时的实测值不该被判红"
        );
        assert!(
            check(&LOAD_JSON_BANKS, LOAD_JSON_BANKS.limit_ms * 1.4).is_err(),
            "1.4× 回归必须被判红"
        );
    }
}
