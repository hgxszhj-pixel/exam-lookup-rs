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

**状态**:✅ 已完成(2026-11-16 合入)—— 报告 `docs/reports/R-017-parity-gate-self-bootstrap.md`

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

**状态**:✅ 已完成(2026-11-16 合入)—— 报告见本轮 R-022 条目

**改**:`crates/exam-engine/src/perf_budget.rs`、`crates/exam-engine/benches/perf.rs`、`.github/workflows/ci.yml`
1. `EXAM_PERF_BUDGET_SCALE=3` 让 CI 阈值放大 3 倍 → 门禁失去了它要抓的回归。改为:**基准阈值不得在 CI 被放大到超过某个上限**,或把 scale 降到能反映真实回归的量级并**断言生效后的阈值**
2. divan 吞 panic → `op` 内 panic 会得到绿灯。改为:在 `op` 内包一层,panic 时置全局失败标志并**让 bench 进程非零退出**
3. 补一条测试:**断言 CI 环境下生效的阈值**确实仍能抓住那个 33.3ms 回归(用构造数据,不依赖真实计时)

**验收**:人为把某条 SQL 改慢(等价于历史上的 `RETURNING` 回归)→ **门禁必须红**,实测 rc≠0;恢复后绿。

---

#### T3 — CI 首次真跑 ⚠️ 需用户动作

**状态**:⛔ 阻塞 —— 需用户执行 `gh auth refresh -h github.com -s workflow`(token 缺 workflow scope,推送带 workflow 的分支会被拒)

**阻塞点**:`gh` token 缺 `workflow` scope → workflow 无法 push。根因修复需用户执行:
```
gh auth refresh -h github.com -s workflow
```
在此之前能做的:补一个 `workflow_dispatch` 手动跑 parity 的入口说明、把 perf job 的 scale 语义写进 job summary。

> ⚠ **不要给 `fmt` 加 `--locked`**(本条一度被建议过,现撤回):`cargo fmt` **没有** `--locked` 参数
> —— `cargo fmt --help` 的选项里只有 `--all` / `--check` / `--package` / `--manifest-path` /
> `--message-format` 等。`cargo fmt` 不是构建命令、不做依赖解析,`--locked` 对它无意义;
> 照原建议执行会变成 `cargo fmt --locked --all -- --check`,rustfmt 收到未知参数 → **fmt 门禁直接报错变红**。
> `--locked` 只对 clippy / test / bench 三步有意义(那三步本来就有)。

**验收**:`ci.yml` 在 GitHub Actions 页面上**至少成功跑过一次**(红绿都算,但必须是真跑)。

---

#### T4a — 钉住 engine 侧 6 项已知未修

**状态**:✅ 已完成 —— 报告 `docs/reports/R-021-engine-known-defects-pinned.md`(钉住,未修)

R-016 的 P2-7/P2-9 中属于 engine 的:
`should_refresh` 忽略 `_interval`(`cache.rs`)、负 TTL ⇒ `u64::MAX` 刷新风暴、poisoned cache `.expect`、DB 读错被吞 ⇒ 退避永不生效、`EngineError::other(String)` 毁掉 downcast、LIKE fallback 评分 `0.0` 排在负 bm25 之上。

**验收**:每项一条 `#[test]`(或 `#[ignore]` + 说明),**实跑确认能红**(`cargo test -- --ignored` 时红),且不破坏现有 173 个测试。

---

#### T4b — 钉住 app 侧 4 项已知未修

**状态**:✅ 已完成(与 T10 合并为一次修复,不只是钉住)—— 报告见本轮 R-025 条目

AppState 无 Signal → 不重渲染;`load_settings` 静默回落到硬编码开发者路径(`state.rs`)；`DbStatus` 无 `Loading` 态;wrongbook `remove`/`clear` 吞写错。

**验收**:同上;且"静默回落硬编码路径"那条必须验证**不会把用户配置覆盖掉**。

---

#### T4c — 钉住杂项 2 项

**状态**:🔶 部分 —— `crawl_cards` 的 `_src` 混入 tags 已修(见 T15);theme `<select>` 项未能证伪,未改

`crawl_cards.rs` 把 `_src` 塞进 `tags`;主题 `<select>` 缺 `value:` 绑定。

---

#### T5 — 判题逻辑抽纯函数 + 表驱动测试 ⭐ 产品核心

**状态**:✅ 已完成 —— 报告 `docs/reports/R-019-practice-grading.md`

**改**:`crates/exam-app/src/ui/practice.rs`(当前 **0 测试**)
1. 抽出纯函数 `is_correct(correct: &str, picked: &str, qtype: &QuestionType) -> bool`
2. 语义按题型分:多选 → **集合相等**(按 `/` 或 `、` 切分);单选 → 严格相等;判断题 → 布尔相等;填空 → 归一化后相等(不得用 `contains`)
3. 表驱动测试覆盖:`"A/B"` vs 选 `"A"`(应**错**)、`"A/B"` vs 选 `"A/B"`(对)、`"AB"` vs `"A"`(错)、`"30分钟"` vs `"3"`(错)、大小写、全角半角

**验收**:新测试先红(能复现 `contains` 的错误判定)→ 改实现 → 绿。**`practice.rs` 测试数从 0 变 >0**。

---

#### T6 — `exam-cli` 补集成测试(440 行 0 测试)

**状态**:✅ 已完成(2026-11-16 合入)—— `crates/exam-cli/tests/cli_integration.rs` 10 条集成测试

**改**:新增 `crates/exam-cli/tests/`(该目录当前不存在)
- `dump` 输出的顶层 key 集合断言
- `_meta.total_questions == Σ 各 bank len(questions)`
- 一个坏 bank 不应让健康 bank 一起消失
- `resolve_data_root` 的路径归一化(`.` / `..` / 相对 / 绝对)

**验收**:`cargo test --locked -p exam-cli` 有测试在跑;CI 的 engine job 覆盖到它们。

---

#### T7 — 卡片语料差分(依赖 T1)

**状态**:⏳ 未开始 —— 配额耗尽前未动工,见 §7「未完成项」

**改**:`exam-cli` 增加 card dump 输出 + `scripts/dump_banks.py` 增加 `dump_cards.py` 对照物 + `parity_check.py` 增加 cards 模式。
**验收**:1278 张卡片中,两侧字段(title/body/tags/src)不一致数为 0;人为改坏一个字段 → parity 红。

---

#### T8 — `answers_*.json` 合并差分(依赖 T1)

**状态**:🔶 前提修正 —— 实测 `answers_*.json` 在 Python 项目根目录(不在 `banks/`),且 1768 题**全部已带 answerKeys**(上游 `ingest_answers.py` 已合并)。故当前无 live bug,但合并过程 0 覆盖。

Python 侧当前显式跳过 `answers_*.json` → 答案合并 0 覆盖。补 `dump_banks.py --with-answers` + parity 模式。
**验收**:3 个 `answers_*.json` 的合并结果两侧一致;人为改坏一处 → parity 红。

---

#### T9 — 检索召回差分(依赖 T1)

**状态**:⏳ 未开始 —— 配额耗尽前未动工,见 §7「未完成项」

Rust `search()` top-N vs `solve.py::lookup` top-N,在 1768 题真实语料上;同时把 R-009 从"延后"改为"有基线"。
**验收**:产出一份**召回差异报告**(允许有差异,但必须**列出并解释**,不能是"没测");任何"语料里存在却搜不到"的查询 → 进缺陷清单。

---

#### T10 — watcher/重建通路测试 + 错误协议类型化

**状态**:✅ 已完成 —— 报告见本轮 R-025 条目

**改**:`crates/exam-app/src/state.rs`
1. `Err(e) if e == "已有重建正在进行"` 这种字符串相等 → 换成类型化错误枚举
2. 集成测试:temp 目录 + watcher → 写文件 → 断言索引被刷新;`stop` 后旧线程不再重建(分支已有 `state.rs:832` 类似测试,需覆盖新路径)

**验收**:改错误文案不再能改变控制流(有测试钉住)。

---

#### T11 — 纯函数层 property 测试(依赖 T5)

**状态**:⏳ 未开始 —— 配额耗尽前未动工,见 §7「未完成项」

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

---

## 7. 本轮(2026-11-16)"通读全项目"追加的 ticket

来源:一次覆盖全仓库的复查(引擎 + CLI + GUI + 文档 + 脚本 + CI)。
新增 ticket 沿用 `T<n>` 编号,报告沿用 `R-<NNN>`。

### T12 — `rebuild()` 失败后留下空索引(HIGH)

**改**:`crates/exam-engine/src/index.rs`
`rebuild()` = `init_schema()` → `truncate()`(独立事务,**已提交**)→ `populate()`(另一个事务)。
`truncate()` 提交后索引已空且落盘;`populate()` 随后失败 → `rebuild()` 返回 `Err`,
但磁盘上已是一个**空库** → 搜索全部 0 命中,直到下次成功重建。
watcher 在编辑器写一半时触发重建即命中。

**验收**:失败的 rebuild 必须**保留旧索引**(行数与内容不变);成功的 rebuild 必须**完全替换**内容。
`populate()` 的错误语义(文件级失败记 issue 并继续;source 级失败记 issue;只有
"一个 bank 都没进来且至少一个 source 整体失败"才算整体失败)**不得改动**。

**状态**:✅ 已完成 —— 报告 `docs/reports/R-023-rebuild-atomicity.md`
(实现:`truncate_in_tx` / `populate_in_tx` 两个自由函数复用调用方事务,
`rebuild()` 一个事务走完 truncate → populate → upsert_meta → commit,失败整体回滚)

---

### T13 — 错题本"原子写"不是原子的(HIGH)

**改**:`crates/exam-app/src/wrongbook.rs`
`write_atomic()` 实为 `std::fs::write`(截断重写),名不副实。写到一半被杀 →
`wrong.json` 截断 → 下次启动 `serde_json::from_str(...).ok()` 静默变**空错题本** →
下次 `add()` 把文件覆盖成只剩新条目 → 历史错题永久丢失,全程零报错。
另外 `export_to` 也是裸 `fs::write`;`remove`/`clear` 吞掉写错误。

**验收**:写必须是同目录 temp → fsync → rename;损坏文件不得静默变空,且**原始字节仍可恢复**;
损坏场景后的下一次写不得销毁那份损坏文件的唯一副本。

**状态**:✅ 已完成 —— 报告 `docs/reports/R-024-wrongbook-durability.md`
(损坏策略:挪到 `<name>.corrupt` 备份 + `tracing::error!` 报警 + 空本启动,
`recovered_from_corrupt()` 暴露备份路径;新增 12 条测试)

---

### T14 — app 侧状态硬化:HIGH + 一组 LOW

**改**:`crates/exam-app/src/state.rs`
1. **H4**:watcher 消费线程持有**共享** `watcher_enabled` 的 clone。`stop_watcher()` 置 false,
   `ensure_watcher()` 又置回 true → 旧线程"复活",继续用**启动时快照**的 data_root/db_path
   重建同一个 db_path → **新索引被旧目录数据覆盖**。
2. **L8**:`Err(e) if e == "已有重建在进行"` 字符串相等决定控制流。
3. **L1**:`default_data_root()` 硬编码开发者绝对路径;`default_db_path()` 相对 `"questions.db"`
   → .app bundle 启动时 CWD=`/` → 写 `/questions.db` 失败。
4. **L2**:`load_settings` 吞掉读/解析错误 → 静默回落默认值 → 下次保存覆盖用户真实配置。
5. `DbStatus` 无 `Loading` 态;8 处过期 `#[allow(dead_code)]`。

**验收**:改错误文案不再能改变控制流;stop+ensure 后旧线程**可验证**已退出(不只是 slot 为 None);
损坏的 settings.json 不会被下次保存覆盖。

**状态**:✅ 已完成 —— 报告见 R-025 条目(新增 7 条测试,exam-app 26 → 33)

---

### T15 — 引擎卫生:调度器吞错 + 间隔失效 + TOCTOU + tags 污染

**改**:`crates/exam-engine/src/{scheduler,cache,types}.rs`、`crates/exam-engine/src/source/{mod,crawl_cards}.rs`
1. `scheduler.rs:134` 缓存**读**错误被 `.ok()` 吞 → `should_refresh` 恒 true → **每 tick 全量重载**,无日志。
2. `scheduler.rs:210` 缓存**写**错误被 `let _ =` 丢弃 → 缓存永不更新 → 同上,同样静默。
3. 6 处 `.expect("cache mutex poisoned")` → 中毒即 panic 打死调度线程。
4. `cache.rs:96` `should_refresh(entry, _interval, now)` **忽略 interval** → 源的分档对已缓存条目无效。
5. `source/mod.rs:159` `load_json_bounded` 先 `metadata()` 再 `read()` → TOCTOU,64 MiB 上限可被绕过。
6. `crawl_cards.rs:191` 把 `_src`(语料库定义句,归属信息)截断 60 字塞进 `tags`(分类命名空间)。

**验收**:每个原本被 `#[ignore]` 钉住的用例**转为常跑并通过**;新规则必须写清语义。

**状态**:✅ 已完成 —— 报告见 R-027 条目。**验收「每个原本被 `#[ignore]` 钉住的用例转为常跑并通过」已全量达成**:6 条全部转常跑(`ignored` 6 → **0**)

---

### T16 — UI 响应性 + 练习页卫生

**改**:`crates/exam-app/src/ui/{ask,cards,practice}.rs`
1. **M4a**:`ask` / `cards` 的 `oninput` 同步跑 FTS/LIKE —— **每敲一键一次全表扫描**,
   且在 UI 线程上(搜索还持 DB 锁,会挡住 watcher 线程重建)。
   改法沿用 `settings.rs` 已有的"后台线程 + oneshot + `dioxus::prelude::spawn`"模式 + 防抖。
2. **L6**:`practice` 的 `SELECT ... FROM q LIMIT 20` 无 `ORDER BY`/`OFFSET` → 永远同样 20 题同样顺序。
3. **L6b**:`filter_map(|r| r.ok())` 静默丢弃映射失败的行。
4. **L6c**:`let _ = wrong_book.add(...)` 丢弃写错误 → 判了分却没进错题本,无提示。

**状态**:✅ 已完成 —— 报告见 R-028 条目

---

### T17 — 文档漂移订正

**改**:`HANDOFF.md`
1. 「229 个文档 / 1.29 GB」为假 —— 实测 `docs` 数组 187 条 / 1,049,806,066 B(约 1.05 GB)。
2. 「173 passed(engine 150 + app 23 + cli 0)」为假 —— 实跑为 176(app 是 26 不是 23)。
3. 报表清单漏列 R-019 / R-021 / 盲区审计报告。
4. **R-014 是真实缺口**(从未存在,同类还有 R-018 / R-020)—— 按"三位递增、不复用"**不补写、不重编号**,
   只在 HANDOFF 写明缺口性质。

**状态**:✅ 已完成 —— 报告 `docs/reports/R-026-doc-drift-correction.md`

---

### T18 — 全仓 `cargo fmt`(让 CI 的 fmt 步骤第一次能过)

**问题**:`.github/workflows/ci.yml` 的 engine job 第一步就是 `cargo fmt --all -- --check`,
而**提交态跑不过** —— 提交时的格式由旧版 rustfmt 产出,当前 rustfmt(1.10,style edition 2024)
会重排 `pub use` 组与 `pub mod` 行(仓库自己的审计记为"73 处 diff")。
后果:CI 会在 fmt 步骤就变红,**根本到不了 perf 门禁** —— 正是"codified 但不可用"。
审计轮为避免噪音决定"合并前丢掉那 28 个脏文件",但那个决定让 fmt 门禁永久红。

**改**:单独一次 `cargo fmt --all` 提交(纯机械,不改语义),让 `cargo fmt --check` 转绿。

**状态**:✅ 已完成 —— ⚠ **仅本地验证**:CI 从未真跑过(见 T3),结论未经 CI 复核

---

### T19 — `docs/platform-training-docs.{md,json}` 抢救入库

**问题**:这两个产物(49,863 B / 121,267 B)只存在于**主 checkout 工作区**,全仓库历史里从没提交过,
而 `HANDOFF.md` 一直在引用它们。审计轮的 HANDOFF 已判定"要救"。

**改**:单独一次提交 rescue(不与任何功能改动混在一起)。

**状态**:✅ 已完成 —— `docs/platform-training-docs.{md,json}` 已入库(2026-11-16)

---

## 8. 未完成项(诚实清单)

本轮有 7 个 ticket **没有完成**(T7 / T8 / T9 / T11 / T4c 的一部分 / N1 / N2),原因与去向如下:

| Ticket | 状态 | 原因 |
|---|---|---|
| **T7** 卡片语料差分 | ⏳ 未开始 | 配额耗尽前 agent 未动工(工作树干净,无半成品) |
| **T8** `answers_*.json` 合并差分 | 🔶 **验收未达成** | 前提已修正(见 T8 状态行:实测无 live bug),但**验收本身没做**:没有 `dump_banks.py --with-answers`,`parity_check.py` 也没有 answers 模式 → 「合并过程 0 差分覆盖」这条链仍是空的 |
| **T9** 检索召回差分 | ⏳ 未开始 | 同上。R-009 仍是"已知偏差,无基线" |
| **T11** 纯函数层 property 测试 | ⏳ 未开始 | 同上。`proptest` 未引入 |
| **T4c** theme `<select>` 缺 `value:` 绑定 | 🔶 **部分** | `crawl_cards` 的 `_src` 混入 tags 已修(T15);`<select>` 那条**未能证伪**,按「不修没证伪的东西」留待下轮 |
| **N1** `shell.rs` 在 `onclick` 里调 `use_navigator()` | ⏳ 未修 | 全仓唯一一处违反本仓约定(`router.rs:68` 才是正确写法),但**未能构造出可复现的失败**,故按"不修没证伪的东西"留待下轮 |
| **N2** `wrong.rs`「全部清空」无二次确认 | ⏳ 未修 | 同上,且依赖 `WrongBookStore::clear` 改返回 `Result`(跨文件 API 变更) |

**T8** 的前提经实测被修正(见 §7 T8 状态行):`answers_*.json` 在 Python 项目根目录,
1768 题全部已带答案 —— 当前**没有**因答案合并导致的错误答案外泄;
但"上游重新合并后 Rust 侧会不会跟着错"这条链路仍 0 差分覆盖。

另有两项**超出本轮修复范围、留给用户决策**的事项:

1. **Dioxus 版本未真正锁死**:`crates/exam-app/Cargo.toml` 写的是 caret `0.7.9`,`Cargo.lock` 实解 **0.7.10**。
   R-004 记为"决策未落地"。要锁成 `=0.7.9` 还是接受 `=0.7.10`,属于依赖契约变更。
2. **CI 从未真跑过**:`gh` token 缺 `workflow` scope,任何带 `.github/workflows/` 改动的分支都推不上去。
   根因修复需用户执行 `gh auth refresh -h github.com -s workflow`。

---

## 9. 本轮 DoD 达成情况(对照 §6)

| §6 条目 | 状态 | 证据 |
|---|---|---|
| 1. 每个 ticket 的验收标准**实跑过**,输出贴进对应 `docs/reports/R-0NN-*.md` | ✅(已完成的 ticket)/ ❌(T7 / T8 / T9 / T11 / T4c 部分 / N1 / N2 未做 —— 见 §8) | R-017 / R-022 / R-023 / R-024 / R-025 / R-026 / R-027 / R-028 |
| 2. **至少 3 条「能让它红」的门禁用例被实跑证明 rc≠0** | ✅ | 见下表 |
| 3. `cargo test --locked --workspace` 全绿且测试数 > 173 | ✅ | **248 个 `#[test]`**(实跑 248 passed + 0 ignored;engine 178 / app 60 / cli 10) |
| 4. 新发现的缺陷全部落成 `docs/reports/` 条目(含复现步骤 + `file:line`) | ✅ | R-022 / R-023 / R-024 / R-025 / R-026 / R-027 / R-028 |
| 5. 集成分支上跑一次 `code-review`,处理完 CRITICAL/HIGH | ✅ | 两轴评审(Standards / Spec)各跑一轮;硬违规已全部整改(错误压平、静默吞错、缺报告、重复实现、Feature Envy、R-015 阈值漂移、perf 阈值机器相关),**结构性项(文件超 800 行 / 函数超 50 行 / `state.rs` 职责发散)留待用户审核** —— 见 §8 |
| 6. 缺陷清单按风险排好序,可直接进入下一轮修复排期 | ✅ | §8「未完成项」+ 本文件 §7 的 T12..T19 |

> **说明:两处不在 T1..T19 清单里的改动**,来自 DoD §6.5 的 code review(Standards 轴)整改 ——
> `crates/exam-app/src/atomic_write.rs`(两份「原子写」实现合并,只留强的那份)与
> `crates/exam-app/src/ui/common.rs`(`SearchExecutor` / `DbStatusBanner` 从 `ui/ask.rs`
> 搬到中立模块,`ui/cards.rs` 不再伸手进兄弟页面)。两者都是评审要求,已单列提交。|

### 第 2 条的门禁证据(逐条)

| 门禁 | 「能让它红」的用例 | 证据 |
|---|---|---|
| T1 parity 门禁 | `scripts/parity_check.py --self-test` 的 5 个变异用例(两侧同字段同时变空 / 一侧缺字段 / 同 bank 内两题对调 / bank meta 漂移 / `_meta.total_questions` 漂移) | 每次变异 CLI **rc=1**;R-017 |
| T2 perf 门禁 | 注入历史上的 `RETURNING` 回归(upsert 写回 `RETURNING rowid`)→ 实测门禁**红** | **实测 rc=1**:注入后 `build_index 实测 25.922 ms > 上限 21.000 ms` → 「perf 预算门禁未通过 —— 退出码 1」;还原后 `p25 17.230 ms ≤ 21.000 ms` → 绿。详见 R-022 |
| T4a engine 钉红 | 6 条 `#[ignore]` 用例 | **6 条全部转为常跑并通过**(ignored 6 → **0**)。其中 2 条(LIKE 兜底 score 排序、`EngineError` 拍平)在本轮**真的修掉了**,不是只解除钉红:LIKE 兜底 score 改成 `-1000.0` 哨兵(实测红:换回 `0.0` 即 `left/right` 不等);`EngineError` 新增 `from_source` 保住类型化 source。详见 R-027 |
| H2 rebuild 原子性 | `failed_rebuild_keeps_previous_index_intact` / `failed_rebuild_with_malformed_bank_keeps_previous_index_intact` | 修复前红(`left: []` vs `right: [("keep-1", …)]`);R-023 |
| H3 错题本原子写 | 6 条(write_atomic 的 inode 不变 / export_to 同样 / 损坏必须被报告 ×3 / 损坏原始字节必须被保留成备份) | 修复前 **8 passed / 6 failed,rc=101**;R-024 |

### 仍然只做到"仅本地验证"的部分

**CI 从未真跑过** —— 推送带 `.github/workflows/` 改动的分支会被 token 的 `workflow` scope 拒绝。
本轮所有门禁结论都标注"仅本地验证"。根因修复需用户执行:

```bash
gh auth refresh -h github.com -s workflow
```
