# R-022 — perf 门禁去假绿灯(缩放只能收紧 + panic 必须算失败)

**日期**:2026-11-16 · **来源**:审计 `docs/reports/2026-11-13-lot-map-research-and-code-audit.md` §3
**票号**:T2(计划文件 `docs/plans/2026-11-13-blind-spot-hunt.md`)
**改动文件**:`crates/exam-engine/src/perf_budget.rs`、`crates/exam-engine/benches/perf.rs`、`.github/workflows/ci.yml`

> **来源说明(诚实记录)**:实现由一个 subagent 完成,会话在写报告前被 **API 配额耗尽(429)**
> 中断 —— 工作树里的代码改动完整保留,本报告由集成方补写,并**独立重跑了验收命令**。

---

## 缺陷

### 缺陷 1 —— CI 把阈值放宽 3 倍,门禁抓不住自己要抓的回归

`.github/workflows/ci.yml` 的 perf job 设 `EXAM_PERF_BUDGET_SCALE: "3"`
(注释写的是"共享 runner 比开发机慢,统一放宽 3 倍")。

但门禁要抓的那个回归**就是** `RETURNING` upsert 导致的变慢(实测 P25 **33.3 ms**),
而预算阈值是 **28 ms**。放宽 3 倍 → 生效阈值 84 ms → **33.3 ms 的回归被放过去了**。

审计实测:注入同样的变慢,在 CI 配置下门禁是**绿的**(rc=0)。
也就是说 —— 这道门禁在 CI 上**从来没抓到过它存在的理由**。

### 缺陷 2 —— divan 吞 panic,`op` 里 panic 得不到绿灯而是"没测到"

divan 0.1.21 在 `thread_pool.rs::broadcast_task` 里用 `catch_unwind` 接住 bench 的 panic,
并把 catch 到的 `Err` **直接 drop**。于是:

> **「没测到」被当成「测过了」。**

2026-11-13 实测:divan 自己会因为那个被 drop 的 panic 留下的空样本再 panic 一次(退出码 101),
但那是 divan 的**内部实现,不是契约** —— 换版本就没了。门禁不能把退出码外包给第三方库。

### 缺陷 3 —— 每个 bench 要自证测的是它名字声称的那条路径

旧 `search_like` 名不副实:多字 CJK 查询会被 FTS 的"按字 OR-join"抢先命中,
**LIKE 兜底根本没跑**,而门禁却在为一个没被测到的路径背书。

---

## 修法

### 1. 缩放系数**只许收紧,不许放宽**

```rust
pub const MAX_SCALE: f64 = 1.0;

pub fn clamp_scale(scale: f64) -> f64 {
    // 非法 / 非正 / NaN → 1.0;上限 MAX_SCALE
    scale.min(MAX_SCALE)
}
```

`EXAM_PERF_BUDGET_SCALE` 现在最多只能把阈值**收紧**(scale < 1),
请求值 > 1 会被夹到 1 并在 bench 输出里写明。CI 里显式写 `"1"`(让人看得见这个旋钮,
以及它只能往 1 以下调)。

**共享 runner 的诚实代价**:绝对阈值是按开发机标定的,CI runner 比开发机慢 >1.6× 时
**这道 job 会误红** —— 这是**故意的**,"宁可误红,不可假绿"。
要根治它,该做的是换一台标定过的 runner,或者把门禁改成"同一台 runner 上跟基准 commit 比"
的相对比较门禁,**不是**把 scale 调大。

### 2. 门禁**自检**:生效阈值还抓得住已知回归吗?

`benches/perf.rs::gate()` 在每次判定前先问一句:

```rust
if !catches_known_regression(budget, effective.limit_ms) {
    fail("门禁自检失败:…… 这道门禁已经废了,别再想用缩放系数放宽它");
}
```

**抓不住 → 门禁自己先失败**,而不是绿着跑完。一道抓不住自己要抓的回归的门禁,
比没有门禁更坏。

### 3. panic 必须变成失败

`perf_budget::run_op` 自己 `catch_unwind` → 记 `GATE_FAILED` 标志位 →
由 `main` 统一决定退出码(1)。`main` 还兜了一层 `catch_unwind(divan::main)` ——
**不拿 divan 的内部实现当契约**。

### 4. 每个 bench 自证路径

bench 自己断言"我确实走了这条路径"(例如 LIKE 兜底 bench 要确认真的落到了 LIKE 分支,
而不是被 FTS 抢先命中)。

---

## 验收(实跑)

```
$ /usr/local/bin/cargo test --locked --workspace
   exam-engine 172 passed / 2 ignored
   → 241 passed / 0 failed / 2 ignored
$ /usr/local/bin/cargo clippy --workspace --all-targets -- -D warnings
   → exit 0
```

新增测试(`crates/exam-engine/src/perf_budget.rs`):

- `ci_scale_cannot_mask_the_returning_regression` —— CI 的 scale **抓不住**那个已知回归;
- `scale_must_not_be_able_to_inflate_the_threshold` —— 缩放**不能**把阈值放大;
- `clamp_scale_caps_at_max_scale` —— 夹紧生效;
- `scale_from_env_is_bounded_by_max_scale` —— 环境变量读出来的也夹紧;
- `a_threshold_that_cannot_catch_the_known_regression_is_rejected` —— 抓不住的阈值**被拒**;
- `every_effective_threshold_catches_its_known_regression` —— 每条预算的生效阈值都抓得住;
- `run_op_turns_a_panic_into_an_error` —— panic → 失败,不是"没测到"。

### 缺陷 4(集成时新发现)—— 阈值是**机器相关**的绝对数字,换台更快的机器就抓不住回归

上面三条修完、门禁"按设计"应该能抓住回归了。**集成方实跑验收时发现它抓不住**:

2026-11-16 在**本机**(rustc 1.99.1,macOS)按计划 §2 实跑「人为把 SQL 改慢」——
注入方式与 `index.rs` 注释里记的历史一致(upsert 写回 `RETURNING rowid`),
同一 fixture、同一 bench 上下文:

| 版本 | 本机实测 P25 | 阈值(28 ms,2026-11-04 在另一台机器上标的) | 门禁 |
|---|---|---|---|
| 修复后(upsert + `SELECT rowid`) | **16.845 ms** | 16.845 ≤ 28.0 | ✓ 绿 |
| 回归版(写回 `RETURNING`) | **24.622 ms** | 24.622 ≤ 28.0 | ✓ **绿 —— 假绿!** |

**28 ms 那个数是 2026-11-04 在另一台机器上标的**(锚点:修复后 22.0 ms / 回归版 33.3 ms)。
本机快约 1.3×,于是同一个回归只到 24.6 ms,**从 28 ms 的阈值底下溜过去了** ——
门禁在自己的 fixture 上**抓不住它存在的理由**。又是「codified 但不可用」。

**修法**:按本机两个实测锚点重新标定阈值,并把锚点提成**具名常量**
(`BUILD_INDEX_FIXED_MS` / `BUILD_INDEX_REGRESSION_MS`),单测不再硬编码数字
(免得再次漂移);另加一条测试断言**阈值必须落在两个锚点之间** ——
以后换机器重量时,只改一边会被这条挡住。

| | 修复后 | 回归版 | 阈值 |
|---|---|---|---|
| 2026-11-04(A 机器) | 22.0 ms | 33.3 ms | 28.0 ms |
| 2026-11-16(本机) | 16.845 ms | 24.622 ms | **21.0 ms** |

### 「能让它红」的证明(**实跑**,不是断言)

按计划 §2 的门禁自举原则,本 ticket 的验收要求**人为把某条 SQL 改慢**
(等价于历史上的 `RETURNING` 回归)→ 门禁必须红(rc≠0)→ 恢复后绿。

**红**(注入 `RETURNING` 变体,`EXAM_PERF_BUDGET_SCALE=1`,与 CI 同配置):

```
$ EXAM_PERF_BUDGET_SCALE=1 cargo bench --locked -p exam-engine --bench perf -- --sample-size 10
├─ build_index   ✗ perf gate build_index
│  perf 预算超限:build_index 实测 25.922 ms > 上限 21.000 ms
│  (median 26.609 / min 24.742 / max 58.483)
perf 预算门禁未通过(见上 ✗ 行) —— 退出码 1
→ rc = 1   ✅ 门禁红了
```

**绿**(还原 `index.rs`):

```
$ EXAM_PERF_BUDGET_SCALE=1 cargo bench --locked -p exam-engine --bench perf -- --sample-size 10
├─ build_index   ✓ perf gate build_index
│  p25 17.230 ms (median 17.695 / min 16.492 / max 21.751) ≤ 21.000 ms (scale 1)
→ rc = 0   ✅ 门禁绿了
```

**对照:旧阈值(28 ms)下同样的注入是绿的** —— 即上面「缺陷 4」表里的
「回归版 24.622 ms ≤ 28.0 ms → ✓ 绿」。所以这次的红是**阈值修好之后**才拿到的。

除实跑之外,这条不再依赖"当时有没有人注入":门禁自己每天检查自己还抓不抓得住
(`ci_scale_cannot_mask_the_returning_regression` 等 7 条常跑断言 +
`build_index_budget_sits_between_the_two_measured_anchors` 锚点夹逼断言)。

---

## 未修 / 留待下轮

- **CI 仍从未真跑过**:推送带 `.github/workflows/` 改动的分支会被 token 的
  `workflow` scope 拒绝,根因修复需用户执行 `gh auth refresh -h github.com -s workflow`。
  本轮所有结论都是**仅本地验证**。
- 相对比较门禁(同 runner 上跟基准 commit 比)未做 —— 那是根治共享 runner 误红的正解,
  但需要 CI 基建,不在本 ticket 范围。
- **预算阈值仍是绝对值** —— 2026-11-16 已按本机重新标定(21.0 ms),但**换机器仍需重量**。
  根治办法是让门禁**机器无关**:在同一轮 bench 里同时量「修复版」和「`RETURNING` 版」,
  断言两者有可观差距(而不是拿阈值跟另一台机器上的常数比)。
  做法上需要一个 `RowidStrategy` 之类的开关让 bench 能跑 RETURNING 变体 ——
  这属于引擎 API 变更,本轮未做,留待下轮。
