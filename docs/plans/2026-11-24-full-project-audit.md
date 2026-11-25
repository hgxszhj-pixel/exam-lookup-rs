# 2026-11-24 通读全项目轮 —— 计划与 ticket 台账

> **基线**:`audit-2026-11-20` @ `424f05e`(283 tests 全绿 · clippy 0 · fmt 0)
> **集成分支**:`audit-2026-11-24`(从上述基线切出)
> **上一轮**:2026-11-13 盲区狩猎轮(`docs/plans/2026-11-13-blind-spot-hunt.md`)+
> 2026-11-16 通读全项目轮 + 2026-11-20 通读全项目轮(`docs/plans/2026-11-20-full-project-audit.md`)
> **轮次说明**:这是**同一件事的第三轮**。前两轮把「找得到的东西」基本找完了
> (2026-11-20 轮:248 → 283 tests,17 个 ticket 落地,只剩 22 条要用户拍板)。
> 本轮的目标**不是**再刷一遍同样的清单,而是补上上一轮**自己承认没做完**的地方。

---

## 0. 目标与非目标

**目标**:把 2026-11-20 轮**明确留白**的三处补掉,顺手清掉它列在「需人工判断」里
**但其实不需要产品决策**的重复实现。

**非目标**:

- 不动 §5.1 的 5 条**产品/契约决策**(CJK+ASCII 混排召回 / `stem_of` 幂等 /
  `stem_exact` 抢先返回 / Dioxus 版本 / CI scope)—— 那些要用户拍板,不是本轮能定的;
- 不重跑前两轮已经做过的 ticket(清单见上一轮 §2.1);
- 不把「超大文件 / 超长函数」当成本轮的主线(上一轮已列为结构性项,留给用户)。

---

## 1. 事实基线(实测,非推断)

| 项 | 实测 |
|---|---|
| 测试 | **301 passed / 0 failed / 0 ignored**(app 87 · cli 13 · engine 202) |
| clippy | `cargo clippy --workspace --all-targets -- -D warnings` → exit 0 |
| fmt | `cargo fmt --all -- --check` → exit 0 |
| 集成分支 | `audit-2026-11-20` @ `424f05e`(本地,**推不上去**:token 缺 `workflow` scope) |
| 上一轮自陈的留白 | ①app 切片审计**「未穷举(几个 UI 页面只做了模式扫描)」** ②GUI 烟测**「点击链路仍缺一环」** ③§5.2 / §5.2b 共 22 条待审 |
| 3 个半成品工作树 | `impl-T21-docs` / `impl-T7-parity` / `impl-T9-recall` —— 里面的活已被 `audit-2026-11-20` 覆盖(逐条比对见 §4),**不要直接合** |

---

## 2. 本轮 ticket

### 2.1 Ticket 台账

| Ticket | 内容 | 归属文件 | 状态 |
|---|---|---|---|
| **U1** | **app crate 穷举审计** —— 上一轮只做了模式扫描,本轮逐文件读完 `crates/exam-app/**`,找出真缺陷 | 只读(出报告) | 🔶 **部分** —— agent 被配额中断,没留下报告;集成方自己查出一条真缺陷(测试会动用户真实数据,已修 R-056)并补上损坏通知。**穷举审计本身未完成** |
| **U2** | **UI 去重** —— `ui/ask.rs` 与 `ui/cards.rs` 81% 重复;`fixture_state`/`render_with_state` 在 4 处各抄一遍;`DbStatusBadge` 与 `DbStatusBanner` 近义组件并存 | `crates/exam-app/src/ui/**` | ✅ **完成** —— R-051:两页 354→142 行(150 行逐字重复消除);4 页 SSR HTML 字节级一致;新增去重回归守卫 |
| **U3** | **Python 脚本卫生** —— `parity_check.py` 1399 行 / `recall_diff.py` 1241 行(仓库自己 800 行上限);判红规则**两份实现**;`recall_diff.py` 的 `explain()` 收 9 个位置参数、4 个裸 bool 成群出现 | `scripts/**` | ✅ **完成** —— R-055:判红规则**一份化**(`scripts/parity_gate.py`,实现数 = 1);R-058:`parity_check.py` 1366 → **4 个模块**(最大 496 行);R-059:`recall_diff.py` 1241 → **4 个模块**(最大 489 行)+ `explain()` 的 9 个位置参数改成 `@dataclass(frozen=True) ExplainInput`(字段顺序与原参数完全一致,3 个裸 bool 换成自解释名字)。**行为逐字节不变**(--self-test / 真实语料三模式 / `--help` 改前改后 diff 均无输出) |
| **U4** | **engine 收口** —— 5 处同款 bank 过滤 SQL 片段;约 95 处 `EngineError::other(format!(...))` 仍拍平类型 | `crates/exam-engine/**` | ✅ **完成** —— R-053:**94 处**错误类型化(4 处刻意保留 `other()` 并写明理由)+ bank 过滤片段归一;11,295 行结果集快照逐字节一致 |
| **U5** | **GUI 点击链路测试** —— 「DOM 点击 → 线程」那一环(上一轮明确缺) | `crates/exam-app/src/background.rs`(新)· `ui/settings.rs` | 🔶 **部分** —— R-062:「起线程 → 干活 → 送回结果」抽成 `background::run_in_background`,**4 条自动化测试**(跑在别的线程 / 结果原样回来 / work panic → Lost / 线程起不来 → SpawnFailed);顺带修掉「线程名含 NUL 会 panic」的真问题。**DOM 事件派发那一半单测走不到**(SSR 不带 `data-dioxus-id`、`Runtime::elements` 是 `pub(crate)`、事件只向上冒泡)—— 留给手工烟测 |
| **U6** | **`CLAUDE.md` 再刷新一次** —— T20 写完它之后又落了 ~20 个 commit;实测它仍写「272 tests」(实际 **283**),且**完全没提** `recall_diff.py` / `dump_cards.py` / `CardItem.source_note` / `EngineError::from_source` / perf 阈值重标定 —— 而这是**每个新会话第一份读的文件** | `CLAUDE.md`(仓库根) | ✅ **完成** —— R-052:87 条断言逐条核对,13 处修、11 处补;新增「重算测试数的命令」 |
| **U7** | **perf 门禁改成机器无关** —— ⚠ **本轮新发现,是 2026-11-16 那次改阈值的副作用**:阈值 28 → 21.0 ms 把 CI perf job 的容忍度从「runner 慢 1.66×」压到「**慢 1.25×**」—— 共享 runner 只要比开发机慢 25% 就误红;且 `ci.yml` 的注释还在写旧的 28 ms / 33.3 ms / 「>1.6×」。修法:bench 里同时量「生产路径」与「`RETURNING` 慢变体」,按**比值**判红(机器无关),而不是拿绝对阈值跟另一个机器上的常数比 | `crates/exam-engine/benches/perf.rs` · `src/perf_budget.rs` · `src/index.rs`(需 `RowidStrategy` 开关)· `.github/workflows/ci.yml` · `scripts/perf_gate_red_test.sh` | ✅ **完成** —— R-057:引擎出 `RowidStrategy` 开关,bench **同一轮同机**量「生产路径 vs `RETURNING` 对照变体」按**比值 ≤ 0.85** 判红(实测 0.66 / 0.68,换机器也成立);绝对阈值退成粗网(21 → 35 ms)并由**机器速度系数**兜住慢机器。**红/绿双向实测**:注入回归 → 比值 1.02 → rc=1;还原 → 比值 0.746 → rc=0(固化成 `scripts/perf_gate_red_test.sh`) |
| **U8** | **抢救上一轮两个「用户提出但从未提交」的功能** —— 本轮新发现:`audit-2026-11-20` 工作树里躺着**未提交**的 T28(练习页一页 5 道,R-050 untracked)与 T29(卡片页浏览模式,**连报告都没有**),外加 T27 的计划条目与 HANDOFF 的测试数 —— 分支上只有代码没有记录,计划里连条目都没有 | 已完成(提交在 `audit-2026-11-20` @ 058c275 / 4050ffe,已合入本分支;与 U2 的 `ui/**` 改动**手工解了冲突**:浏览模式接进 U2 的共享组件结构,浏览 SQL 挪进 `AppState::browse_cards`) | ✅ |

| **U9** | **测试不许碰用户的真实数据目录** —— 本轮新发现:`bootstrap_from` 无条件走
`WrongBookStore::load_or_default()` → `dirs::data_dir()/exam-lookup-rs/wrong.json`,**不可重定向**;
而文件损坏时 `load_from` 会 `park_corrupt()` **把用户的真实文件改名**。
每个 app 测试都调 `bootstrap_from` ⇒ 在真实错题本恰好损坏的机器上,`cargo test` 会动用户那份文件。
顺带:4 个未使用依赖(`exam-cli` 的 serde/thiserror/tracing、`exam-app` 的 dioxus-router-macro、
`exam-engine` 的 anyhow)去掉;R-024 承诺但没做的「损坏通知」补上 | `crates/exam-app/src/**` ·
`crates/exam-cli/Cargo.toml` · `crates/exam-engine/Cargo.toml` | ✅ **完成** —— R-056 |


```
U1(审计) ──▶ U5(按审计结论补测试/修缺陷)
U2 ──┐
U3 ──┼──▶ 集成分支跑一次 code-review(两轴)
U4 ──┤
U6 ──┘
U8(合入 audit-2026-11-20 的抢救)──▶ 与 U2 的 ui/** 改动需人工解冲突
```

U2 / U3 / U4 / U6 文件集互不重叠,可并发。U1 只读,与谁都不冲突。

---

## 3. 关闭标准(沿用 `docs/agents/issue-tracker.md`)

一个 ticket 关闭需**同时**满足:

1. 状态字面量写在本文件的 ticket 条目上;
2. 验收标准**实跑过**,输出贴进对应 `docs/reports/R-0NN-*.md`(含复现步骤 + `file:line`);
3. 涉及门禁/判定脚本的改动,**必须**有一条「能让它红」的用例被实跑确认 rc≠0;
4. 代码已合入 `audit-2026-11-24`,且 `cargo test --locked --workspace` 全绿。

---

## 4. 3 个半成品工作树的处置(逐条比对,不盲合)

| 工作树 | 未提交内容 | 与 `audit-2026-11-20` 的关系 | 处置 |
|---|---|---|---|
| `impl-T21-docs` | 改了 HANDOFF / README / docs/* | **功能**已由 `f7a8805 docs: 订正第二轮文档漂移(D-07..D-27)` 覆盖 | 内容已被更新版本取代 |
| `impl-T7-parity` | 改了 `exam-cli/src/main.rs`、`cli_integration.rs`、`dump_banks.py`、`parity_check.py`;新增 `dump_cards.py` | **功能**已由 `5bd783a feat(parity): parity 门禁补上卡片语料 / 合并答案 / 顺序维度(T7 + T8 + C-04)` 覆盖;`scripts/dump_cards.py` **已在分支上** | 内容已被更新版本取代 |
| `impl-T9-recall` | 新增 `crates/exam-engine/tests/` + `scripts/recall_diff.py` | `scripts/recall_diff.py` **已在分支上**(由 `b86cfa9 feat(engine): 检索召回差分基线` 落地);`crates/exam-engine/tests/` 里只有 `tmp_tok_probe.rs` —— **一次性调试探针**,不是测试 | 探针不是产物 |

**逐文件比对结论**:三个工作树的版本与集成分支**逐行都不同** —— 但方向是它们**落后 20+ 个 commit**
(它们的基线是 `48d15e1`,集成分支已经是 `fe9cf15`)。**没有一个文件是「分支上没有而它有」的**
(除 `tmp_tok_probe.rs` 与 `.cargo-verify-target/` 这两个一次性产物)——
也就是说它们**没有**分支缺的东西,只是更旧。

**处置**:**没有删这三个工作树** —— 它们不是本轮建的,删别人(别的会话)的工作树不该由我顺手做。
它们的三个功能都已在集成分支上(更新的、且过了全套门禁的版本),留给用户自己处置。
`impl-T9-recall` 里的 `crates/exam-engine/tests/tmp_tok_probe.rs` 是一次性调试探针(文件名就叫 tmp),
**不该入库**。

**比对方法**:逐文件比对本工作树的工作区版本与 `audit-2026-11-20` 上的同名文件,
只在**本工作树有、分支上没有**且**有实际内容**时才捞回来。三个工作树都没有这样的内容。

---

## 5. 本轮 DoD 达成情况

- [x] 每个落地的 ticket 的验收标准**实跑过**,输出贴进对应 `docs/reports/R-0NN-*.md`
      (R-051 / R-052 / R-053 / R-055 / R-056 / **R-057**)
- [x] 涉及门禁的改动**有 rc≠0 的实跑证明**:
      · parity 门禁判红规则一份化 → `--self-test` 与真实语料输出改前改后**逐字节一致**
      · T2 perf 门禁 → 注入 `RETURNING` 变体,**实测 25.922 ms > 上限 21.000 ms → 退出码 1**
      · U2 UI 去重 → 4 页 SSR HTML 归一化后**逐字节一致**;去重守卫抄回即变红
      · U4 bank 过滤片段归一 → 11,295 行结果集快照**逐字节一致**
      · **U7 perf 门禁机器无关 → 注入 `RETURNING` 变体,比值 1.024 > 0.85 → 退出码 1;
        还原 → 比值 0.746 → 退出码 0**(固化成 `scripts/perf_gate_red_test.sh`)
- [x] `cargo test --locked --workspace` 全绿,测试数 283 → **303**(HEAD 基线,R-056 落地后)→ **305**(U7 +3:
      `perf_budget` 的 `#[test]` 26 → 29)→ **309**(U5 +4:`background.rs` 的 4 条)
- [x] 集成分支上跑一次 `code-review`(两轴)—— Standards 轴的硬违规已整改;
      Spec 轴指出的「报告与代码对不上」「DoD 自证」等文档失真已全部订正
- [x] `cargo fmt --all -- --check` exit 0;`cargo clippy --workspace --all-targets -- -D warnings` exit 0

### 本轮**没有**做到的(诚实清单)

| Ticket | 状态 | 原因 |
|---|---|---|
| **U1** app crate 穷举审计 | 🔶 部分 | agent 被 API 配额耗尽(429)中断,没留下报告。集成方自己查出一条真缺陷(测试动用户数据,已修 R-056),但**逐文件穷举审计本身没做完** |
| **U3** 两个脚本拆到 800 行以下 | ✅ 完成(R-058 + R-059) | 两个脚本各拆成 4 个模块,最大 496 行;`explain()` 改具名结构;行为逐字节不变(已由集成方复跑 `dump_parity.sh` 端到端 rc=0) |
| **U5** GUI 点击链路测试 | 🔶 部分(R-062) | 我们自己写的那一环(点击 → 后台线程 → 结果回 UI)有 **4 条自动化测试**;**DOM 事件派发**那一半**公开 API 走不到**(详见 R-062 §4)—— 留给手工烟测 |
| **U7** perf 门禁机器无关 | ✅ 完成(R-057) | 比值判据 + 机器速度系数;红/绿双向实测通过,红的那次固化成 `scripts/perf_gate_red_test.sh` |

### U7 的残余风险(留给下轮,**不阻塞**)

| 项 | 说明 |
|---|---|
| 其余五项 perf 指标没有比值判据 | `search_fts` / `search_like` / `search_cards_fts` / `load_json_banks` / `load_crawl_cards` 的 `regression_ms` 仍是 `None` —— 它们靠绝对阈值 + 机器速度系数。**与硬件慢慢相关的回归**可能被速度系数一起放宽掉(最坏 4× 以内可能漏)。根治要给每一项配同机对照变体 —— 另一个 ticket 的量 |
| 速度系数是粗的 | 用 `build_index` 的对照变体量,却要套到 `search_fts` 上(CPU-bound 之间大致同比例,IO-bound 不一定)。误差 ±30% 量级,那些阈值本身留的余量是 42%~100%,够用但不精确 |
| `BUILD_INDEX_REGRESSION_MS` 仍跟机器绑死 | 它现在同时是「回归版实测 P25」和「速度系数基准」。两条腿共用一个数是**有意的**(改一处忘一处会让阈值标定和速度基准各说各话),但换机器仍要重量这一个常量 |

