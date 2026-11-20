# Full-Project Audit — 2026-11-20 通读全项目轮

**集成分支**:`audit-2026-11-20`(基线 `blind-spot-hunt-2026-11-16` @ `5e9a845`)
**上一轮计划**:`docs/plans/2026-11-13-blind-spot-hunt.md`(T1..T19,本轮继承其 §8「未完成项」)
**上一轮报告**:`docs/reports/R-001`..`R-028`(`R-014`/`R-018`/`R-020` 从未存在,编号不复用)
**本轮报告**:`docs/reports/R-029-*.md` 起
**tracker 约定**:`docs/agents/issue-tracker.md`(本仓库不用 GitHub Issues)

## 0. 目标与非目标

**目标**:通读整个项目,找出**坏掉的 / 不一致的 / 低效的 / 不需要的**东西。
- 有把握的 → 本轮直接修掉(带能红的验收用例)
- 没把握的 → 落进 §5「留给用户审核」清单,附复现步骤与 file:line

**非目标**:
- 不做依赖契约变更(Dioxus 锁版本、换 SQLite FTS tokenizer 等)—— 属用户决策
- 不做纯风格重构(命名、注释排版)
- 不重开上一轮已关闭的 ticket

## 1. 事实基线(实测,非推断)

| 维度 | 数值 | 来源 |
|---|---|---|
| Crates | engine(lib)+ app(bin,Dioxus 0.7)+ cli(bin) | `Cargo.toml` |
| Tests | 248 passed(engine 178 / app 60 / cli 10),**0 `#[ignore]`** | 上一轮 HANDOFF;本轮复跑确认 |
| Lint | `cargo clippy --workspace --all-targets -- -D warnings` exit 0 | 同上 |
| fmt | `cargo fmt --all -- --check` exit 0(上一轮 T18 已全仓落地) | 同上 |
| 真实数据 | 22 banks / 1768 Q / 1278 cards / 0 errors;题目级 parity 0/1768(0.00%) | R-011 / R-017 |
| perf 门禁 | `build_index` 上限 21.0 ms(2026-11-16 按本机锚点重标定) | R-022 |

## 2. 本轮 ticket 图

### 2.1 继承自上一轮 §8 的未完成项(ID 沿用原计划,不复用)

| Ticket | 状态 | 内容 | 阻塞于 |
|---|---|---|---|
| **T7** | ⏳ 未开始 | 卡片语料差分:`exam-cli` 加 card dump + `dump_cards.py` 对照物 + `parity_check.py` cards 模式 | — |
| **T8** | 🔶 验收未达成 | `answers_*.json` 合并差分:`dump_banks.py --with-answers` + parity answers 模式 | — |
| **T9** | ⏳ 未开始 | 检索召回差分:Rust `search()` top-N vs Python `solve.py::lookup` top-N(1768 题真实语料) | — |
| **T11** | ⏳ 未开始 | 纯函数层 property 测试(`proptest`):`norm`/`stem_of`/`cjk_expand`/`build_fts_term`/`escape_like`/`is_correct` | — |
| **T4c** | 🔶 部分 | theme `<select>` 缺 `value:` 绑定(未能证伪) | 证伪后才动 |
| **N1** | ⏳ 未修 | `shell.rs` 在 `onclick` 里调 `use_navigator()`(未能构造复现) | 证伪后才动 |
| **N2** | ⏳ 未修 | `wrong.rs`「全部清空」无二次确认(需 `WrongBookStore::clear` 改返回 `Result`) | — |

### 2.2 本轮新发现(编号从 T20 起,避免与历史 ID 冲突)

> 审计分片:engine / app / cli+scripts / docs+hygiene / cross-cutting dead-code。
> 每条发现按「有把握可直接修」与「需人工决策」分流,分流理由见各条目的 **分流** 行。

#### 文档 / 仓库卫生分片(已审完:28 条,13×P1 + 15×P2)

| Ticket | 内容 | 分流 | 状态 |
|---|---|---|---|
| **T20** | `CLAUDE.md` 按新基线重写(旧版写于旧 `main`:129 tests / SCHEMA_VERSION=2 / 写死 data_root / 未 fmt —— 全部过时) | 有把握 | ⏳ 进行中 |
| **T21** | 文档漂移第二轮:`architecture.md`(perf 35→21、路由 `/learn` 不存在、engine 89→178 tests)、`engine-design.md`(tokio / `run_loop` / `fetch.rs` 全不存在)、`port-from-python.md`(`LoadResult.answers` 字段不存在)、`README.md`(报告索引缺 R-017..R-028、缺 `--locked`)、`R-021`(0 `#[ignore]` 且 2 项已真修,需补 supersede 注)、`R-024`(3 个测试名已改名)、plan `cargo fmt --locked`(该 flag 不存在)、`ci.yml` perf 作业可能永远不会红 | 有把握(除 D-28) | ⏳ 进行中 |

#### 死代码 / 必要性分片(已审完:14 条 + 备注项)

| Ticket | 内容 | 分流 | 状态 |
|---|---|---|---|
| **T22a** | app crate 死代码:`with_conn`(无调用)、`loading` 标志(只写不读)、6 处 `#[allow(dead_code)]` 无生产调用者、`app.rs` 无效 import、app 自带一份 `now_secs`(engine 已导出同一份) | 有把握 | ⏳ 进行中 |
| **T22b** | engine crate 死代码:`build_with_source`(仅测试用的第二条建库路径,复制 8 段 DDL 且跳过迁移)、`parse_options`/`to_bank_options`/`norm_borrowed`(仅测试调用)、`Scheduler::len`→`is_empty` 死链、`is_cjk` 与 `search.rs` 那份逐字节相同 | 有把握 | ⏸ 等 T11 落地后再动(`parse.rs`/`search.rs` 冲突) |

> 死代码分片同时确认:**没有任何依赖是死的** —— `inventory` / `divan` / `notify` / `notify-debouncer-mini` / `rusqlite(bundled)` / `dioxus-ssr` 全部在用。

#### engine 分片(已审完:12 条,3×P1 复现)

| Ticket | 内容 | 分流 | 状态 |
|---|---|---|---|
| **T23a** | engine 缺陷修复 A(不与他人抢文件):E-03 缓存写失败 → `due:true` 无视 `Interval`,每 tick 重载(P1,已复现)· E-04 `rebuild().banks`=5 vs `stats().banks`=3 · E-05 `last_rebuild_at` 写的是 `unix:<secs>` · E-06 `fetched_at=i64::MIN` 溢出(debug panic / release 永不刷新)· E-09 两份手搓 `tempdir` 与已有 `tempfile` dev-dep 重复 · E-10 `.bak` 过滤不可达 · E-11 死变量 | 有把握 | ⏳ 进行中 |
| **T23b** | E-01 `try_stem_exact` 不带 bank 过滤 → `--bank a` 返回别的 bank 的题(P1,已复现)· E-02 `search_cards` 的 FTS/LIKE 无 `src` 过滤 → `with_bank` 对卡片是空操作(P1,已复现) | 有把握 | ⏸ 等 T11 落地(`search.rs` 冲突) |
| **T22b** | engine 死代码(与 T23b 合并到同一批,同样等 `parse.rs`/`search.rs` 空闲):E-07/DC-05 `build_with_source` 是仅测试用的第二条建库路径,跳过 `init_schema`/迁移 → 旧库下每行 `ON CONFLICT` 失败 → **0 题且 `issues` 为空却返回 Ok**(静默丢数据,已复现)· E-08/DC-06 `parse_options`/`to_bank_options`/`norm_borrowed`(~90 行,仅测试调用)· DC-07 `Scheduler::len`→`is_empty` 死链 · DU-01 `is_cjk` 与 `search.rs` 那份逐字节相同 | 有把握 | ⏸ 等 T23b |

> engine 分片明确**未发现**:SQL 注入(全部参数化)、路径穿越、引擎生产路径的 panic/unwrap、资源泄漏、FTS rowid 扇出。

### 2.3 阻塞关系

```
T1(CLI card dump)──┐
                    ├─▶ T7(卡片 parity 绿)──▶ T8(answers parity 绿)
T2(parity 模式扩展)─┘
T9(召回差分报告) ── 独立
T11(proptest)   ── 独立(注意 Cargo.lock 同步,--locked 门禁会拦)
T20..(本轮新发现) ── 按各自阻塞关系
```

## 3. 关闭标准(沿用 `docs/agents/issue-tracker.md`)

一个 ticket 关闭需**同时**满足:

1. 计划文件里该 ticket 状态字面量写成「已完成」
2. 验收标准**已实跑验证**;凡涉及门禁/判定脚本的改动,必须有一条「能让它红」的用例实跑确认 rc≠0
3. 涉及缺陷的,在 `docs/reports/` 有对应条目(含复现步骤 + file:line)
4. 代码变更已合入集成分支,且 `cargo test --locked --workspace` 全绿

## 4. 风险与约束

| 风险 | 处置 |
|---|---|
| `--locked` + `Cargo.toml` 改动 | 新增 dev-dep(`proptest`)必须同步 `Cargo.lock`,否则门禁直接失败(T11 特别注意) |
| toolchain 锁 `1.99.1` | 本机 `rustc 1.99.1`;新依赖必须兼容 |
| parity 需 Python 源 | 数据根 `/Users/hgxszhj/x_videos-dowloads/exam-lookup/` 只读;CI runner 上没有 → parity 只本地跑 |
| CI 从未真跑过 | token 缺 `workflow` scope,带 `.github/workflows/` 改动的分支推不上去;本轮所有门禁结论标注「仅本地验证」 |
| 引用旧报告数字 | `R-015` 的「1760 Q 0.00%」与当前分支不可比(main 与分支 `stem_of` 实现不同),引用必须标注分支 |

## 5. 留给用户审核(本轮不自动修)

_(审计完成后填写)_

## 6. 本轮 DoD

- [ ] 每个 ticket 的验收标准**实跑过**,输出贴进 `docs/reports/R-029-*.md`
- [ ] 新增/修改的门禁至少 1 条「能让它红」的用例被实跑证明 rc≠0
- [ ] `cargo test --locked --workspace` 全绿,测试数 ≥ 248
- [ ] 新发现缺陷落成 `docs/reports/` 条目(含复现步骤 + file:line)
- [ ] 集成分支上跑一次 `code-review`,CRITICAL/HIGH 全部处理
- [ ] §5 清单交付用户审核
