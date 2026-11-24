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
| 测试 | **283 passed / 0 failed / 0 ignored**(app 73 · cli 13 · engine 197) |
| clippy | `cargo clippy --workspace --all-targets -- -D warnings` → exit 0 |
| fmt | `cargo fmt --all -- --check` → exit 0 |
| 集成���支 | `audit-2026-11-20` @ `424f05e`(本地,**推不上去**:token 缺 `workflow` scope) |
| 上一轮自陈的留白 | ①app 切片审计**「未穷举(几个 UI 页面只做了模式扫描)」** ②GUI 烟测**「点击链路仍缺一环」** ③§5.2 / §5.2b 共 22 条待审 |
| 3 个半成品工作树 | `impl-T21-docs` / `impl-T7-parity` / `impl-T9-recall` —— 里面的活已被 `audit-2026-11-20` 覆盖(逐条比对见 §4),**不要直接合** |

---

## 2. 本轮 ticket

### 2.1 Ticket 台账

| Ticket | 内容 | 归属文件 | 状态 |
|---|---|---|---|
| **U1** | **app crate 穷举审计** —— 上一轮只做了模式扫描,本轮逐文件读完 `crates/exam-app/**`,找出真缺陷 | 只读(出报告) | ⏳ |
| **U2** | **UI 去重** —— `ui/ask.rs` 与 `ui/cards.rs` 81% 重复;`fixture_state`/`render_with_state` 在 4 处各抄一遍;`DbStatusBadge` 与 `DbStatusBanner` 近义组件并存 | `crates/exam-app/src/ui/**` | ⏳ |
| **U3** | **Python 脚本卫生** —— `parity_check.py` 1399 行 / `recall_diff.py` 1241 行(仓库自己 800 行上限);判红规则**两份实现**;`recall_diff.py` 的 `explain()` 收 9 个位置参数、4 个裸 bool 成群出现 | `scripts/**` | ⏳ |
| **U4** | **engine 收口** —— 5 处同款 bank 过滤 SQL 片段;约 95 处 `EngineError::other(format!(...))` 仍拍平类型 | `crates/exam-engine/**` | ⏳ |
| **U5** | **GUI 点击链路测试** —— 「DOM 点击 → 线程」那一环(上一轮明确缺) | 待 U2 落地后定 | ⏳ |
| **U6** | **`CLAUDE.md` 再刷新一次** —— T20 写完它之后又落了 ~20 个 commit;实测它仍写「272 tests」(实际 **283**),且**完全没提** `recall_diff.py` / `dump_cards.py` / `CardItem.source_note` / `EngineError::from_source` / perf 阈值重标定 —— 而这是**每个新会话第一份读的文件** | `CLAUDE.md`(仓库根) | ⏳ |
| **U7** | **perf 门禁改成机器无关** —— ⚠ **本轮新发现,是 2026-11-16 那次改阈值的副作用**:阈值 28 → 21.0 ms 把 CI perf job 的容忍度从「runner 慢 1.66×」压到「**慢 1.25×**」—— 共享 runner 只要比开发机慢 25% 就误红;且 `ci.yml` 的注释还在写旧的 28 ms / 33.3 ms / 「>1.6×」。修法:bench 里同时量「生产路径」与「`RETURNING` 慢变体」,按**比值**判红(机器无关),而不是拿绝对阈值跟另一个机器上的常数比 | `crates/exam-engine/benches/perf.rs` · `src/perf_budget.rs` · `src/index.rs`(需 `RowidStrategy` 开关)· `.github/workflows/ci.yml` | ⏳ **阻塞于 U4**(都归 U4 的 `crates/exam-engine/**`) |
| **U8** | **抢救上一轮两个「用户提出但从未提交」的功能** —— 本轮新发现:`audit-2026-11-20` 工作树里躺着**未提交**的 T28(练习页一页 5 道,R-050 untracked)与 T29(卡片页浏览模式,**连报告都没有**),外加 T27 的计划条目与 HANDOFF 的测试数 —— 分支上只有代码没有记录,计划里连条目都没有 | 已完成(提交在 `audit-2026-11-20` @ 058c275 / 4050ffe,待合入本分支) | ✅ |

### 2.2 阻塞关系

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
| `impl-T21-docs` | 改了 HANDOFF / README / docs/* | 上一轮 `f7a8805 docs: 订正第二轮文档漂移(D-07..D-27,只改文档)` 已覆盖 | **丢弃**(重复且更旧) |
| `impl-T7-parity` | 改了 `exam-cli/src/main.rs`、`cli_integration.rs`、`dump_banks.py`、`parity_check.py`;新增 `dump_cards.py` | 上一轮 `5bd783a feat(parity): parity 门禁补上卡片语料 / 合并答案 / 顺序维度(T7 + T8 + C-04)` 已覆盖;`scripts/dump_cards.py` **已在分支上** | **丢弃**(重复且更旧) |
| `impl-T9-recall` | 新增 `crates/exam-engine/tests/` + `scripts/recall_diff.py` | `scripts/recall_diff.py` **已在分支上**;`crates/exam-engine/tests/` 里只有 `tmp_tok_probe.rs` —— **一次性调试探针**,不是测试 | **丢弃**(探针不是产物) |

**比对方法**:逐文件比对本工作树的工作区版本与 `audit-2026-11-20` 上的同名文件,
只在**本工作树有、分支上没有**且**有实际内容**时才捞回来。三个工作树都没有这样的内容。

---

## 5. 本轮 DoD 达成情况

- [ ] U1 的审计结论全部落成 `docs/reports/R-0NN-*.md`(有缺陷的)或明确记录「无缺陷」
- [ ] U2 / U3 / U4 的验收标准实跑过,输出贴进报告
- [ ] 涉及门禁的改动(U3 的判红规则合并)**有 rc≠0 的实跑证明**
- [ ] `cargo test --locked --workspace` 全绿,测试数 283 → 不降
- [ ] 集成分支上跑一次 `code-review`(两轴)
- [ ] §5.1 的 5 条产品决策**原样留给用户**,不被本轮偷偷改掉
