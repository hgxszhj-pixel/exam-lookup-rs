# Blind-Spot Hunt — 未被发现缺陷的狩猎计划

**基线**:`worktree-audit-fix-2026-11-04` @ `f4735c7`(18 commits,含 P0-1/P1-1..P1-4/P2-3/P2-6/P2-10 修复 + R-016 审计 + CI + perf 门禁)
**集成分支**:`blind-spot-hunt-2026-11-13`(从 `f4735c7` 切出)
**日期**:2026-11-13 · **方法**:3 个隔离子代理(架构 / 分支现状 / 盲区地图)+ 主对话逐条复核
**上游文档**:`docs/reports/2026-11-13-lot-map-research-and-code-audit.md`(main 侧的 8 条缺陷与复核证据)

---

## 0. 目标与非目标

**目标**:找出**至今没人发现过**的缺陷,并且把"能发现它们"的那几道门禁修到**真的能红**。

**非目标**:
- 不重报 R-016 已记录的项(那 12 项是"已知未修",归 T4 钉住,不算新发现)
- 不做 fuzz / mutation(要 nightly + 改 CI,见 §5 风险)
- 不改 `docs/port-from-python.md` 已声明的端口范围(12 个模块明确不移植)

---

## 1. 事实基线(全部实测,非推断)

| 项 | 分支状态 |
|---|---|
| 测试数 | **173** `#[test]`(main 129),分布:engine 130 / app 23 / **cli 0** |
| 零测试文件 | `exam-cli/src/main.rs`(440 行,8 个子命令)、`practice.rs`、`ask.rs`、`cards.rs`、`wrong.rs`、`shell.rs`、`app.rs`、`router.rs`、`main.rs`、`ui/mod.rs`、`error.rs`、`lib.rs`、`benches/perf.rs`、`examples/smoke_realdata.rs` |
| 测试工具 | **一个都没有**:proptest / quickcheck / cargo-fuzz / llvm-cov / tarpaulin / cargo-mutants / insta 全部零命中 |
| CI | 仅分支有 `.github/workflows/ci.yml`(97 行):engine(fmt+clippy+test)、app(clippy+test)、perf(bench,`EXAM_PERF_BUDGET_SCALE=3`)。`--locked` 用在 clippy/test/bench,**没用在 fmt**。无覆盖率门禁、**无 parity job**。**该 workflow 从未真跑过**(push token 缺 `workflow` scope) |
| Python 原版 | **在机器上,离线可用**:`/Users/hgxszhj/x_videos-dowloads/exam-lookup` —— 83 个 `.py` + `banks/`(17) + `crawl/`(5 个 `*问答.json`) + `answers_*.json`(3)。参照契约:`solve.py`(702 行,`norm`/`stem_of`/`lookup`)、`kb.py`(395 行,CJK bigram 倒排)、`kb_db.py`(984 行)、`ingest_answers.py`(142 行)、`make_cards.py`(256 行)、`qbank.py`(63 行) |
| 真实语料 | 22 banks / 1768 Q / 1278 cards |

**核心判断**:差分测试(Rust vs Python)**今天就能离线跑**,且 Python 侧就是规范。这是本轮最高杠杆的手段。

---

## 2. 门禁自举原则(来自 `common/testing.md`,本计划的硬约束)

> 「已 codified」≠「有效」—— 没验过能红的门禁,只是看起来在工作。

因此本计划里**任何**门禁/判定脚本的改动,必须附一条「能让它红」的用例,并**实跑确认 rc≠0**。禁止交出"写完但没验过能红"的门禁。

---

## 3. 缺陷候选 → Ticket 映射

| 候选 | 位置 | 为什么能藏 bug | Ticket |
|---|---|---|---|
| parity 按**位置**配对 + 丢 `None`/`""`/`[]` 字段 | `scripts/parity_check.py:56-87,113-166` | 两侧同时丢字段 → 隐形;两题对调 → 判等。**parity 绿 ≠ 语义对** | **T1** |
| parity 不比较 bank `meta` / `_meta.total_questions` | `parity_check.py:93-111` vs `exam-cli/src/main.rs:307` | Rust 丢 `year`/`sourceNote` 而题目逐字相同 → 0.00% 仍然绿 | **T1** |
| perf 门禁在 CI 上阈值 ×3 | `benches/perf.rs:227-228` + `ci.yml:90-92` | 它要抓的 33.3ms `RETURNING` 回归在 CI 上会**通过** | **T2** |
| divan 吞 panic → op 内 panic 得绿灯 | `benches/perf.rs:370-374` | 门禁测了个寂寞 | **T2** |
| 判题用 `contains` | `practice.rs:109`(0 测试) | 多选 `"A/B"` 只选 A → 判**正确**;填空 `"30分钟"` 选 `"3"` → 判正确。**这就是产品本身** | **T5** |
| `exam-cli` 440 行 0 测试 | `exam-cli/src/main.rs` | `run_dump` 是 parity 的参照生产者;它若静默丢字段/丢 bank,而 Python 侧被重新生成去对齐 → **门禁绿在坏移植上** | **T6** |
| 1278 张卡片**不在任何 dump 里** | `exam-cli/src/main.rs:308-325`(只 map `r.questions`)+ `dump_banks.py`(只 glob `banks/*.json`) | 整个卡片语料 0 差分覆盖 | **T7** |
| `answers_*.json` 合并 0 差分覆盖 | `dump_banks.py` 显式 `continue` 跳过 | 答案合并错了(parity 照样绿)→ **错答案发给用户** | **T8** |
| 检索召回一致性(R-009 延后) | `search.rs` vs `solve.py::lookup` | 1768 题真实语料上,Rust FTS 与 Python bigram 召回差异无任何断言 | **T9** |
| watcher/重建通路 0 测试 + 字符串错误协议 | `state.rs:457` `Err(e) if e == "已有重建在进行"` | 改个文案就把"跳过"静默改成"重建失败" | **T10** |
| R-016 已记录未修的 12 项 | 见 T4a/T4b/T4c | 已知,但没有能红的测试钉住 | **T4a/b/c** |
| 纯函数层无性质测试 | `parse.rs`/`search.rs` 的 `norm`/`stem_of`/`cjk_expand`/`build_fts_term`/`escape_like` | CJK 边界 bug 只会让检索静默失灵 | **T11**(依赖 T5) |

---

## 4. Ticket 图

```
                    ┌─────────────────────────────┐
                    │ T1 parity 门禁修到能红        │  (meta/_meta + 按 id 配对 + 不丢空字段 + self-test 变异)
                    └──────────┬──────────────────┘
                               │ 依赖(共用同一脚本)
              ┌────────────────┼────────────────┐
              ▼                ▼                ▼
        ┌──────────┐    ┌──────────┐    ┌──────────────┐
        │T7 卡片差分 │    │T8 answers │    │T9 检索召回差分 │
        └──────────┘    └──────────┘    └──────────────┘

  ┌──────────┐   ┌──────────┐   ┌──────────┐   ┌──────────────┐
  │T2 perf门禁│   │T5 判题   │   │T6 cli测试 │   │T4a/b/c 钉已知 │
  └──────────┘   └────┬─────┘   └──────────┘   └──────────────┘
                      │ 依赖(复用抽出的纯函数)
                      ▼
                 ┌──────────┐
                 │T11 proptest│
                 └──────────┘

  ┌──────────┐   ┌──────────┐
  │T3 CI 真跑 │   │T10 watcher│
  └──────────┘   └──────────┘
```

**Frontier(现在就能开工,彼此文件不重叠)**:`T1` `T2` `T5` `T6` `T10` `T4a` `T4b` `T4c`

**被阻塞**:`T7` `T8` `T9`(等 T1)、`T11`(等 T5)、`T3`(等用户给 token scope)

### Ticket 清单

每个 ticket 的验收标准都遵循同一条:**改动必须能被证明会红**。

---

#### T1 — parity 门禁修到"能红"(地基,最高优先)

**改**:`scripts/parity_check.py`
1. `_norm_question` 停止丢弃 `None`/`""`/`[]` 字段 → 改成保留键、值为 `None` 也参与比较(否则两侧同时丢字段 = 隐形)
2. `compare()` 从**按位置**配对改为**按 `id`** 配对(id 缺失时回退到位置并显式标注)
3. 新增 bank `meta` 与 `_meta.total_questions` 的比较(两侧 JSON 里都已有,只是没比)
4. `--self-test` 增加两个变异用例:(a) 两侧同一字段同时变空 → **必须红**;(b) 同一 bank 内两题对调 → **必须红**

**验收**:
- `python3 scripts/parity_check.py --self-test` 全绿,且**其中至少 2 个变异用例实跑确认 rc≠0**
- 一条"人为把 Rust 侧某个字段改坏 → parity 必须红"的端到端验证(用真实语料或构造 fixture)
- 真实语料下 `scripts/dump_parity.sh` 仍能跑完并给出**可解释的数字**(分母现在是什么)

**风险**:`parity_check.py` 需要 Python 源(`~/x_videos-dowloads/exam-lookup`);CI runner 上没有 → 只能本地跑 + `workflow_dispatch`。

---

#### T2 — perf 门禁去假绿灯

**改**:`crates/exam-engine/src/perf_budget.rs`、`crates/exam-engine/benches/perf.rs`、`.github/workflows/ci.yml`
1. `EXAM_PERF_BUDGET_SCALE=3` 让 CI 阈值放大 3 倍 → 门禁失去了它要抓的回归。改为:**基准阈值不得在 CI 被放大到超过某个上限**,或把 scale 降到能反映真实回归的量级并**断言生效后的阈值**
2. divan 吞 panic → `op` 内 panic 会得到绿灯。改为:在 `op` 内包一层,panic 时置全局失败标志并**让 bench 进程非零退出**
3. 补一条测试:**断言 CI 环境下生效的阈值**确实仍能抓住那个 33.3ms 回归(用构造数据,不依赖真实计时)

**验收**:人为把某条 SQL 改慢(等价于历史上的 `RETURNING` 回归)→ **门禁必须红**,实测 rc≠0;恢复后绿。

---

#### T3 — CI 首次真跑 ⚠️ 需用户动作

**阻塞点**:`gh` token 缺 `workflow` scope → workflow 无法 push。根因修复需用户执行:
```
gh auth refresh -h github.com -s workflow
```
在此之前能做的:把 `ci.yml` 里 **`--locked` 用在 `fmt` 上**(现在 fmt 不用 `--locked`,与其它步骤不一致)、补一个 `workflow_dispatch` 手动跑 parity 的入口说明、把 perf job 的 scale 语义写进 job summary。

**验收**:`ci.yml` 在 GitHub Actions 页面上**至少成功跑过一次**(红绿都算,但必须是真跑)。

---

#### T4a — 钉住 engine 侧 6 项已知未修

R-016 的 P2-7/P2-9 中属于 engine 的:
`should_refresh` 忽略 `_interval`(`cache.rs`)、负 TTL ⇒ `u64::MAX` 刷新风暴、poisoned cache `.expect`、DB 读错被吞 ⇒ 退避永不生效、`EngineError::other(String)` 毁掉 downcast、LIKE fallback 评分 `0.0` 排在负 bm25 之上。

**验收**:每项一条 `#[test]`(或 `#[ignore]` + 说明),**实跑确认能红**(`cargo test -- --ignored` 时红),且不破坏现有 173 个测试。

---

#### T4b — 钉住 app 侧 4 项已知未修

AppState 无 Signal → 不重渲染;`load_settings` 静默回落到硬编码开发者路径(`state.rs`)；`DbStatus` 无 `Loading` 态;wrongbook `remove`/`clear` 吞写错。

**验收**:同上;且"静默回落硬编码路径"那条必须验证**不会把用户配置覆盖掉**。

---

#### T4c — 钉住杂项 2 项

`crawl_cards.rs` 把 `_src` 塞进 `tags`;主题 `<select>` 缺 `value:` 绑定。

---

#### T5 — 判题逻辑抽纯函数 + 表驱动测试 ⭐ 产品核心

**改**:`crates/exam-app/src/ui/practice.rs`(当前 **0 测试**)
1. 抽出纯函数 `is_correct(correct: &str, picked: &str, qtype: &QuestionType) -> bool`
2. 语义按题型分:多选 → **集合相等**(按 `/` 或 `、` 切分);单选 → 严格相等;判断题 → 布尔相等;填空 → 归一化后相等(不得用 `contains`)
3. 表驱动测试覆盖:`"A/B"` vs 选 `"A"`(应**错**)、`"A/B"` vs 选 `"A/B"`(对)、`"AB"` vs `"A"`(错)、`"30分钟"` vs `"3"`(错)、大小写、全角半角

**验收**:新测试先红(能复现 `contains` 的错误判定)→ 改实现 → 绿。**`practice.rs` 测试数从 0 变 >0**。

---

#### T6 — `exam-cli` 补集成测试(440 行 0 测试)

**改**:新增 `crates/exam-cli/tests/`(该目录当前不存在)
- `dump` 输出的顶层 key 集合断言
- `_meta.total_questions == Σ 各 bank len(questions)`
- 一个坏 bank 不应让健康 bank 一起消失
- `resolve_data_root` 的路径归一化(`.` / `..` / 相对 / 绝对)

**验收**:`cargo test --locked -p exam-cli` 有测试在跑;CI 的 engine job 覆盖到它们。

---

#### T7 — 卡片语料差分(依赖 T1)

**改**:`exam-cli` 增加 card dump 输出 + `scripts/dump_banks.py` 增加 `dump_cards.py` 对照物 + `parity_check.py` 增加 cards 模式。
**验收**:1278 张卡片中,两侧字段(title/body/tags/src)不一致数为 0;人为改坏一个字段 → parity 红。

---

#### T8 — `answers_*.json` 合并差分(依赖 T1)

Python 侧当前显式跳过 `answers_*.json` → 答案合并 0 覆盖。补 `dump_banks.py --with-answers` + parity 模式。
**验收**:3 个 `answers_*.json` 的合并结果两侧一致;人为改坏一处 → parity 红。

---

#### T9 — 检索召回差分(依赖 T1)

Rust `search()` top-N vs `solve.py::lookup` top-N,在 1768 题真实语料上;同时把 R-009 从"延后"改为"有基线"。
**验收**:产出一份**召回差异报告**(允许有差异,但必须**列出并解释**,不能是"没测");任何"语料里存在却搜不到"的查询 → 进缺陷清单。

---

#### T10 — watcher/重建通路测试 + 错误协议类型化

**改**:`crates/exam-app/src/state.rs`
1. `Err(e) if e == "已有重建正在进行"` 这种字符串相等 → 换成类型化错误枚举
2. 集成测试:temp 目录 + watcher → 写文件 → 断言索引被刷新;`stop` 后旧线程不再重建(分支已有 `state.rs:832` 类似测试,需覆盖新路径)

**验收**:改错误文案不再能改变控制流(有测试钉住)。

---

#### T11 — 纯函数层 property 测试(依赖 T5)

引入 `proptest`(纯 dev-dependency,不进产物),对 `norm` / `stem_of` / `cjk_expand` / `build_fts_term` / `escape_like` / `is_correct` 做性质验证:幂等性、CJK 不丢字、`escape_like` 后能命中、判题集合相等律。
**验收**:`cargo test --locked` 绿;能构造出让旧实现变红的输入。

---

## 5. 风险与约束

| 风险 | 处置 |
|---|---|
| CI 从未真跑过 | T3 单独处理;在此之前所有门禁结论都标注"仅本地验证" |
| `--locked` + `Cargo.toml` 改动 | 新增 dev-dep(`proptest`)必须同步更新 `Cargo.lock`,否则 CI 直接失败(T11 要特别注意) |
| toolchain 锁 `1.99.1` | 本机 `rustc 1.99.1` 一致;新增依赖必须兼容该版本 |
| parity 需要 Python 源 | CI runner 上没有 → parity 只能本地跑或 `workflow_dispatch`;**不要**为了 CI 把 parity 删掉 |
| 分支合并冲突 | 本计划全部在 `blind-spot-hunt-2026-11-13` 上做,不污染待合并的 `worktree-audit-fix-2026-11-04` |
| `docs/reports/R-015` 的 "1760 Q 0.00%" 与 main 不可比 | main 与分支的 `dump_banks.py::stem_of` 实现不同;引用该数字时必须标注分支 |

---

## 6. 完成定义(DoD)

1. 每个 ticket 的验收标准**实跑过**,并把输出贴进对应的 `docs/reports/R-0NN-*.md`
2. **至少 3 条"能让它红"的门禁用例被实跑证明 rc≠0**(不满足此条的 ticket 不算完成)
3. `cargo test --locked --workspace` 全绿且测试数 > 173
4. 新发现的缺陷全部落成 `docs/reports/` 条目(含复现步骤 + file:line)
5. 集成分支上跑一次 `code-review`,并处理完 CRITICAL/HIGH
6. 缺陷清单按风险排好序,可直接进入下一轮修复排期
