# Full-Project Audit — 2026-11-20 通读全项目轮

**集成分支**:`audit-2026-11-20`(基线 `blind-spot-hunt-2026-11-16` @ `5e9a845`)
**上一轮计划**:`docs/plans/2026-11-13-blind-spot-hunt.md`(T1..T19,本轮继承其 §8「未完成项」)
**上一轮报告**:`docs/reports/R-001`..`R-028`(`R-014`/`R-018`/`R-020` 从未存在,编号不复用)
**本轮报告**:`docs/reports/R-029` 起 —— 实际用了 R-032 / R-033 / R-035 / R-038 / R-039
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

| 维度 | 本轮开始时 | 本轮结束时 |
|---|---|---|
| Tests | 248(engine 178 / app 60 / cli 10) | **268**(engine 191 / app 64 / cli 13) |
| Lint | `cargo clippy --workspace --all-targets -- -D warnings` exit 0 | 同 |
| fmt | `cargo fmt --all -- --check` exit 0 | 同 |
| perf 门禁 | 6 个 divan 门禁 exit 0 | 同(build_index 补了自证) |

## 2. Ticket 图与最终状态

### 2.1 本轮落地(✅ 已完成,均带「能让它红」的实跑证明)

| Ticket | 内容 | 报告 |
|---|---|---|
| **T11** | 纯函数层 property 测试(`proptest`,dev-dep only):`norm`/`cjk_expand`/`stem_of`/`build_fts_term`/`escape_like`/`is_correct` | R-032 |
| **T20** | `CLAUDE.md` 按新基线重写(旧版写于旧 `main`:129 tests / SCHEMA_VERSION=2 / 写死 data_root / 未 fmt —— 全部过时) | — |
| **T22a** | app crate 死代码:`with_conn`、`loading` 标志(只写不读)、6 处 `#[allow(dead_code)]`、无效 import、重复的 `now_secs` | R-035 |
| **T23b** | **E-01** `try_stem_exact` 不带 bank 过滤(P1)· **E-02** `search_cards` 无 `src` 过滤(P1) | R-038 |
| **T24** | **C-03** perf 门禁的 `build_index` bench 补自证(空索引 ⇒ rebuild 变快 ⇒ 门禁刷绿) | R-039 |
| **T25a** | **C-02** CLI 在「索引 0 题 / source 全炸」时退出码仍是 0(P1) | R-039 |
| **E-03** | 调度器:缓存写失败 ⇒ source 每个 tick 重载一次,`Interval` 档位被绕过(P1) | R-039 |

### 2.2 本轮未完成(诚实清单)

| Ticket | 状态 | 原因 |
|---|---|---|
| **T7 / T8** | 🔶 **未落地** | parity 卡片/答案差分的实现 agent 在写了一半时被 API 配额 429 中断;工作树里留有半成品(未提交),**未验证未合并** |
| **T9** | 🔶 **未落地** | 检索召回差分:agent 同样被 429 中断,半成品(`scripts/recall_diff.py`、`crates/exam-engine/tests/`)在 `impl-T9-recall` 工作树里,未验证 |
| **T21** | 🔶 **未落地** | 文档漂移第二轮(`architecture.md` / `engine-design.md` / `port-from-python.md` / `README.md` 报告索引等 28 条):agent 被 429 中断,半成品在 `impl-T21-docs` 工作树里,未验证 |
| **T23a** | 🔶 **部分未落地** | E-04(`rebuild().banks` vs `stats().banks`)/ E-05(`last_rebuild_at` 写的是 `unix:<secs>`)/ E-06(`fetched_at=i64::MIN` 溢出)/ E-09(两份手搓 `tempdir`)/ E-10(`.bak` 过滤不可达)/ E-11(死变量)—— agent 被 429 中断,工作树是空的 |
| **T22b** | ⏸ **未开始** | engine 死代码(`build_with_source` 仅测试用且跳过迁移 → 旧库下 0 题却返回 Ok;`parse_options` 等 ~90 行;`Scheduler::len` 死链;`is_cjk` 重复)—— 需与 T11/T23b 串行(同文件),本轮 T11/T23b 已落地,下轮可做 |
| **T4c / N1 / N2** | ⏸ **未动** | 上一轮就「未能证伪」的三项(theme `<select>` 缺 `value:`、`shell.rs` 的 `onclick` 里调 hook、错题本「全部清空」无二次确认)—— 按「不修没证伪的东西」留待下轮 |
| **app 切片审计** | ⏸ **未完成** | 5 个审计分片里,app 那个 agent 被 429 中断且**没有落任何笔记** —— app crate 仍有未审区域 |

### 2.3 阻塞关系

```
T11 ──▶ T23b(search.rs)──▶ T22b(engine 死代码,同文件)
T7 ──▶ T8(共用 parity 工具链)
T9 ──▶ 召回基线(可与 R-033 的修复决策合并)
```

## 3. 关闭标准(沿用 `docs/agents/issue-tracker.md`)

1. 计划文件里该 ticket 状态字面量写成「已完成」
2. 验收标准**已实跑验证**;凡涉及门禁/判定脚本的改动,必须有一条「能让它红」的用例实跑确认 rc≠0
3. 涉及缺陷的,在 `docs/reports/` 有对应条目(含复现步骤 + file:line)
4. 代码变更已合入集成分支,且 `cargo test --locked --workspace` 全绿

## 4. 风险与约束

| 风险 | 处置 |
|---|---|
| `--locked` + `Cargo.toml` 改动 | 新增 dev-dep(`proptest`)必须同步 `Cargo.lock` —— 本轮已同步,`cargo test --locked` 通过 |
| toolchain 锁 `1.99.1` | 本机 `rustc 1.99.1`;proptest 1.12.0 与之兼容(已实跑) |
| parity 需 Python 源 | 数据根 `/Users/hgxszhj/x_videos-dowloads/exam-lookup/` 只读;CI runner 上没有 → parity 只本地跑 |
| CI 从未真跑过 | token 缺 `workflow` scope,带 `.github/workflows/` 改动的分支推不上去;本轮所有门禁结论标注「仅本地验证」 |

## 5. 留给用户审核(本轮**没有**自动修的)

### 5.1 需要产品/契约决策

| # | 事项 | 依据 |
|---|---|---|
| 1 | **CJK + ASCII 混排查询召回异常**:搜「中文abc」时,真正该命中的题分数 ≈ 0,被排在无关结果之后(实测见 R-033)。修法有两条(索引侧也拆 CJK/ASCII vs 查询侧不拆),都动跨语言契约 | R-033 §2 |
| 2 | **`stem_of` 不幂等**:忠实复刻了 Python 端 `solve.py::stem_of` 的分支逻辑,改它 = 改跨语言契约 | R-033 §1 |
| 3 | **Dioxus 版本未真正锁死**:`Cargo.toml` 写 caret `0.7.9`,lockfile 实解 `0.7.10`。R-004 记为「决策未落地」 | 上一轮 §8 |
| 4 | **CI 从未真跑过**:token 缺 `workflow` scope,根因需用户跑 `gh auth refresh -h github.com -s workflow` | 上一轮 §8 |

### 5.2 需要人工判断的结构性项(上轮已列,本轮未动)

| # | 事项 | 依据 |
|---|---|---|
| 5 | `state.rs` 职责发散(一个文件承担 settings / db / wrong_book / watcher / rebuild 锁) | 上轮 code review 结构性项 |
| 6 | 超大文件 / 超长函数(>800 行 / >50 行) | 上一轮 R-016 |
| 7 | `ui/ask.rs` 与 `ui/cards.rs` 81% 重复;`fixture_state` / `render_with_state` 在 4 处各抄一遍 | 死代码分片备注项 |
| 8 | `DbStatusBadge` 与 `DbStatusBanner` 两个近义组件并存 | 死代码分片备注项 |
| 9 | `Interval` 六档里只有一档在生产里用到 | 死代码分片备注项 |
| 10 | `search` / `search_cards` 与 `try_like` / `try_like_card` 的「cap + LIKE 编排」重复 | DU-04 |
| 11 | `SchedulerConfig` 只有一个旋钮、只有一个取值、只有测试在设 | UA-01 |
| 12 | Rust 的 `PUNCT_CHARS`/`stem_of` 与 `scripts/dump_banks.py` 的同名逻辑是**两语言两份**,已经漂移过一次 | DU-03 |
| 13 | `EngineError::other(format!(...))` 拍平了约 95 处错误类型,只有 10 处用了 `from_source` | engine 分片备注项 |
| 14 | 16 个 `pub` 项在 **binary crate** 里,`RebuildError` 从不跨到 UI | DC-09 |

### 5.3 本轮新发现、尚未修

| # | 事项 | 依据 |
|---|---|---|
| 15 | **parity 门禁对「整个题库文件解析不了」完全失明(P0)**:两侧共享「坏文件就跳过」的语义 ⇒ 截断一个 bank 文件后(1768→1718 题),门禁仍输出 `✅ parity OK` / rc=0 | C-01 |
| 16 | **parity 的「题目顺序」维度在配对降级到 `mixed` 时静默失效**,摘要行却照打「0 处不一致」 | C-04 |
| 17 | `rebuild().banks`=5 与 `stats().banks`=3 在同一个库上不一致 | E-04 |
| 18 | `meta.last_rebuild_at` 里存的是 `unix:<secs>`(键名与值不符) | E-05 |
| 19 | `cache.rs` 的 `fetched_at = i64::MIN` 会整数溢出(debug panic / release 永不刷新) | E-06 |
| 20 | `crawl_cards.rs` 的 3 个 `#[allow(dead_code)]` serde sink + 一个带未读字段的 `RawMeta` | DC-08 |
| 21 | `json_banks.rs` / `crawl_cards.rs` 各有一份手搓 `tempdir` 模块(`tempfile` 已是 dev-dep) | E-09 |
| 22 | 两处 `.bak` 跳过规则不可达(扩展名判断先触发) | E-10 |

## 6. 本轮 DoD 达成情况

- [x] 每个落地的 ticket 的验收标准**实跑过**,输出贴进对应 `docs/reports/R-0NN-*.md`
- [x] 涉及门禁/退出码的改动,**3 条**「能让它红」的用例被实跑证明转红(E-03 / C-02 / C-03;另有 E-01 / E-02 / T11 共 3 条)
- [x] `cargo test --locked --workspace` 全绿,测试数 248 → 268
- [x] 新发现的缺陷落成 `docs/reports/` 条目(含复现步骤 + file:line):R-032 / R-033 / R-035 / R-038 / R-039
- [ ] 集成分支上跑一次 `code-review` —— **未做**(配额 429 中断,见 §2.2 的诚实清单)
- [x] §5 清单交付用户审核
