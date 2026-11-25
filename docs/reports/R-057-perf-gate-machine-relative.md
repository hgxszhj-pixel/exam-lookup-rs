# R-057 —— perf 门禁改成**机器无关**

- **日期**:2026-11-25
- **ticket**:U7(审计轮 `docs/plans/2026-11-24-full-project-audit.md`)
- **状态**:✅ 已落地(代码 + 门禁 + 文档),有**红/绿双向实测证据**
- **改动文件**:
  `crates/exam-engine/src/index.rs` · `crates/exam-engine/src/perf_budget.rs` ·
  `crates/exam-engine/benches/perf.rs` · `scripts/perf_gate_red_test.sh` ·
  `.github/workflows/ci.yml` · `docs/reports/R-PERF.md`

---

## 1. 问题(实测,不是推断)

perf 门禁的 `build_index` 阈值,在 2026-11-16 被从 **28 ms 改成 21.0 ms**。
那是一次**有实测依据**的改动(本机锚点:修复后 16.845 ms / 回归版 24.622 ms),
但它有一个**没人注意到的副作用**:

| 阈值 | 开发机基线 | 已知回归(`RETURNING`) | CI 共享 runner 的容忍度 |
|---|---|---|---|
| 28 ms(2026-11-04 标的) | 16.8 ms | 24.6 ms | 门禁**绿的 —— 回归放过去了** |
| 21.0 ms(2026-11-16 改的) | 16.8 ms | 24.6 ms | 抓得住,但 runner 只要比开发机慢 **1.25×** 就**误红** |

**21 ms 把 CI 的容忍度从 1.66× 压到了 1.25×**,而 `ci.yml` 的注释里还写着
旧的「28 ms / 33.3 ms / >1.6×」—— 三处数字互相矛盾,没人对得上。

两头不讨好:
- 阈值**够松**(28 ms)→ 抓不住自己要抓的回归(假绿灯);
- 阈值**够紧**(21 ms)→ 共享 runner 必误红(假红灯)。

根因是同一个:**绝对阈值是跟某台机器绑死的数**。

## 2. 修法:两条腿走路

### 腿一 —— 比值判据(机器无关)抓「已知回归」

同一轮 bench、同一台机器、同一个 fixture,量两个变体:

| 变体 | 做法 | 谁在用 |
|---|---|---|
| 生产路径 | upsert 之后用主键索引 `SELECT rowid` 查回来 | `IndexBuilder::rebuild` |
| 对照变体 | upsert 语句自己带 `RETURNING rowid`(历史实现,慢 ~1.5×) | **只给 bench 用** |

判据:**`生产路径 P25 / 对照变体 P25 ≤ 0.85`**。

比值在两台机器上实测分别是 **0.66 / 0.68** —— **换机器也成立**。
退化成对照变体时比值 = **1.0** → 判红。

> 实现:`crates/exam-engine/src/index.rs` 新增 `RowidStrategy` 枚举 +
> `rebuild_with(data_root, strategy)`;`rebuild()` 走 `Lookup`(生产路径不变)。

### 腿二 —— 机器速度系数(按硬件快慢)兜住绝对阈值

绝对阈值不再承担「抓已知回归」的职责,退成**量级级别的粗网**。
但慢机器上它还是会误红 ⇒ 用**对照变体当测速器**:

```
speed = 本机对照变体 P25 / 开发机对照变体 P25(基准 = BUILD_INDEX_REGRESSION_MS)
生效阈值 = limit_ms × clamp_scale(环境缩放) × clamp_speed(speed)
```

- 慢机器 → `speed > 1` → 阈值自动放宽(共享 runner 不误红);
- 快机器 → `speed < 1` → 阈值自动收紧(更严);
- `speed` 夹在 **[0.5, 4.0]**:再慢也不超过 4 倍(给回归留门)。

## 3. 过程中踩到的两个坑(都已修,都写进了代码注释)

### 坑 1 —— `clamp_scale` 把速度系数悄悄夹没了

最初写成 `budget.effective(scale * speed)`。`clamp_scale` 的上限是
**1.0**(`MAX_SCALE` = 「阈值只许收紧,不许放宽」),于是 `scale * speed > 1`
被整个夹到 1.0 —— **恰好把「慢机器」这个唯一需要放宽的场景作废**。

修法:两个系数**分开走**。环境缩放走 `clamp_scale`(≤ 1.0,人的旋钮),
机器速度系数走新的 `clamp_speed`([0.5, 4.0],硬件补偿)。

> 教训:两个**性质不同**的系数合成一个,是把两个不变量一起弄丢。

### 坑 2 —— 比值门禁量的是**硬编码常量**,不是生产代码 ⚠️

第一版比值门禁里,「生产路径」是这样量的:

```rust
op_build_index_with(&fx, RowidStrategy::Lookup)   // ← 写死了
```

于是**把生产路径改成 `Returning` 之后,门禁仍然是绿的** —— 它量的根本不是
生产代码。**实跑才发现**(这是本轮最重要的一次实测):

```
✓ perf gate build_index 比值   prod P25 18.296 ms / returning P25 27.317 ms = 0.670 ≤ 0.85
```

生产代码已经是 `RETURNING` 了,门禁还报 0.670。

修法:「生产路径」必须走**真的 `rebuild()`**(`op_build_index`),
对照变体才显式指定 `RowidStrategy::Returning`。改完再跑同一实验:

```
✗ build_index 比值门禁:生产路径 P25 24.728 ms / RETURNING 对照 P25 24.348 ms = 1.016 超过上限 0.85
perf 预算门禁未通过(见上 ✗ 行) —— 退出码 1
```

**一道量错对象的门禁比没有门禁更坏** —— 这跟 2026-11-13 审计 T2
(门禁写了但抓不住东西)是同一类错,只是换了个马甲。

## 4. 证据

### 绿(生产路径 = `Lookup`)

```
$ cargo bench --bench perf ; echo $?
  ✓ perf gate build_index 比值   prod P25 18.178 ms / returning P25 24.357 ms = 0.746 ≤ 0.85  (机器速度系数 0.99×)
├─ build_index         ✓ perf gate build_index        p25   17.894 ms … ≤   34.624 ms (scale 1, 机器速度系数 0.99×)
├─ load_crawl_cards    ✓ …   0.381 ms … ≤ 1.187 ms
├─ load_json_banks     ✓ …   0.572 ms … ≤ 2.473 ms
├─ search_cards_fts    ✓ …   1.075 ms … ≤ 2.473 ms
├─ search_fts          ✓ …   1.153 ms … ≤ 2.473 ms
╰─ search_like         ✓ …   0.956 ms … ≤ 2.968 ms
0
```

### 红(生产路径被注入已知回归)

把 `rebuild()` 改成 `rebuild_with(data_root, RowidStrategy::Returning)` 后:

```
$ cargo bench --bench perf ; echo $?
  ✗ build_index 比值门禁:生产路径 P25 24.669 ms / RETURNING 对照 P25 24.084 ms = 1.024 超过上限 0.85 —— 代码可能退化成 RETURNING 慢变体了
├─ build_index         ✓ perf gate build_index        p25   23.656 ms … ≤   34.235 ms (scale 1, 机器速度系数 0.98×)
…
perf 预算门禁未通过(见上 ✗ 行) —— 退出码 1
1
```

**注意这里 absolute 阈值(34.2 ms)是绿的** —— 这正是设计意图:
粗网放过「量级」级别的劣化,比值判据负责抓「已知回归」。

### 可重复执行

上面的红/绿实验固化成了脚本:

```bash
bash scripts/perf_gate_red_test.sh
```

它把生产路径临时改成 `RETURNING`,跑 bench,断言 **rc ≠ 0 且输出里有比值门禁的失败行**,
然后**原样恢复**(无论成败都恢复,`trap` 保证)。脚本自身 rc=0 表示「门禁确实变红了」。

## 5. 单元测试(在 `perf_budget.rs` 里,`cargo test` 会跑)

| 测试 | 断言 |
|---|---|
| `build_index_ratio_separates_fixed_from_regressed` | 实测锚点比值 0.684 ≤ 0.85 判绿;退化成对照变体(比值 1.0)判红 |
| `the_ratio_criterion_goes_red_when_production_degenerates` | 判据**能变红**;「测不到」(0 / NaN)不当成「没超限」 |
| `speed_factor_scales_the_threshold_but_stays_inside_its_cap` | 慢机器放宽、快机器收紧、上限 4×;**环境缩放单独用时永远不放大阈值** |
| `clamp_speed_caps_at_max_and_rejects_garbage` | 非法值退回 1.0(测速器坏了不该让门禁失效) |
| `ci_scale_cannot_mask_the_returning_regression` | 环境缩放夹到 1.0(不放大);比值判据与缩放无关 |
| `a_threshold_that_cannot_catch_the_known_regression_is_rejected` | 门禁自检的两种形态都还成立 |

## 6. 残余风险(诚实交代)

1. **绝对阈值对 `build_index` 以外的五项仍然没有「已知回归」参照**
   (`regression_ms: None`)。它们靠机器速度系数统一缩放,判据仍是绝对阈值。
   后果:在那五项上,**与硬件慢慢相关的回归**(比如「某条 SQL 在所有机器上都慢了 1.3×」)
   会被速度系数一起放宽掉。速度系数夹在 4× 以内,所以最坏情况是「回归 ≤ 4× 时可能漏」。
   要根治得给每一项都配一个同机的对照变体 —— 那是另一个 ticket 的量。
2. **速度系数是**粗**的**:它用 `build_index` 的对照变体量,却要套到 `search_fts` 上。
   CPU-bound 的 op 之间大致同比例,IO-bound 的不一定。误差估计在 ±30% 量级,
   而那些阈值本身留的余量是 42%~100%,够用但不精确。
3. **对照变体必须与生产路径只差一个 `RETURNING`** —— 这一点靠
   `Q_UPSERT_SQL` 提在循环外保证(否则对照变体每行多一次 `format!` 分配,
   会污染比值)。
4. **`BUILD_INDEX_REGRESSION_MS` 仍是跟机器绑死的数** —— 它现在同时是
   「回归版实测 P25」和「速度系数基准」。换机器要重量**这一个**常量。
   两条腿共用一个数是有意的(改一处忘一处就会让阈值标定和速度基准各说各话)。

## 7. 复现

```bash
# 绿
cargo bench --bench perf ; echo $?          # → 0

# 红(自动注入 + 自动还原)
bash scripts/perf_gate_red_test.sh ; echo $? # → 0(=「门禁确实变红了」)

# 单元测试
cargo test -p exam-engine --lib perf_budget
```
