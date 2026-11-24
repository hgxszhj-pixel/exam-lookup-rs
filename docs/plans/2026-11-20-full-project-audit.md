# Full-Project Audit — 2026-11-20 通读全项目轮

**集成分支**:`audit-2026-11-20`(基线 `blind-spot-hunt-2026-11-16` @ `5e9a845`)
**上一轮计划**:`docs/plans/2026-11-13-blind-spot-hunt.md`(T1..T19,本轮继承其 §8「未完成项」)
**上一轮报告**:`docs/reports/R-001`..`R-028`(`R-014`/`R-018`/`R-020` 从未存在,编号不复用)
**本轮报告**:`docs/reports/R-029` 起 —— 实际用了 **R-032 / R-033 / R-035 / R-038 / R-039 / R-040 / R-041 / R-042 / R-043 / R-044 / R-045 / R-046**(12 份;R-029/R-030/R-031/R-034/R-036/R-037 未使用)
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
| Tests | 248(engine 178 / app 60 / cli 10) | **272**(engine 195 / app 64 / cli 13) |
| Lint | `cargo clippy --workspace --all-targets -- -D warnings` exit 0 | 同 |
| fmt | `cargo fmt --all -- --check` exit 0 | 同 |
| perf 门禁 | 6 个 divan 门禁 exit 0 | 同(build_index 补了自证) |
| parity 门禁 | 题目级 0/1768 | 题目级 0/1768 · **卡片级 0/1278** · **合并答案 0/193** |

## 2. Ticket 图与最终状态

### 2.1 本轮落地(✅ 已完成,均带「能让它红」的实跑证明)

| Ticket | 内容 | 报告 |
|---|---|---|
| **T11** | 纯函数层 property 测试(`proptest`,dev-dep only):`norm`/`cjk_expand`/`stem_of`/`build_fts_term`/`escape_like`/`is_correct` | R-032 |
| **T20** | `CLAUDE.md` 按新基线重写(旧版写于旧 `main`:129 tests / SCHEMA_VERSION=2 / 写死 data_root / 未 fmt —— 全部过时) | — |
| **T21** | 文档漂移第二轮(D-07..D-27):`architecture.md`/`engine-design.md`/`port-from-python.md`/`README.md` 报告索引/`R-021`/`R-024`/`HANDOFF.md` 等 | R-041 |
| **T22a** | app crate 死代码:`with_conn`、`loading` 标志(只写不读)、**4 处** `#[allow(dead_code)]`(基线共 7 处,删掉 4 处,**3 处保留**:state.rs:492、wrongbook.rs:76、wrongbook.rs:142 —— 都是「UI 还没接线但先留着」的)、无效 import、重复的 `now_secs` | R-035 |
| **T22b + T23a** | engine 死代码 + 剩余缺陷:`build_with_source`(跳过迁移 ⇒ 旧库 0 题却 Ok)· `parse_options` 等 ~90 行 · `is_cjk` 重复 · E-04 banks 口径 · E-05 `last_rebuild_at` · E-06 溢出 · E-09 `tempdir` · E-10 `.bak` · E-11 死变量 | R-040 |
| **T23b** | **E-01** `try_stem_exact` 不带 bank 过滤(P1)· **E-02** `search_cards` 无 `src` 过滤(P1) | R-038 |
| **T24** | **C-03** perf 门禁的 `build_index` bench 补自证(空索引 ⇒ rebuild 变快 ⇒ 门禁刷绿) | R-039 |
| **T25a** | **C-02** CLI 在「索引 0 题 / source 全炸」时退出码仍是 0(P1) | R-039 |
| **T25b** | **C-01 [P0]** parity 门禁对「整个题库文件读不出来」完全失明 | R-042 |
| **T7 + T8 + C-04** | parity 补上卡片语料 / 合并答案 / 顺序维度(卡片 0/1278 · 答案 0/193) | R-043 |
| **T9** | 检索召回差分基线(960 条查询 · 缺陷 0 · R-033 影响面量到 17.5%) | R-044 |
| **E-03** | 调度器:缓存写失败 ⇒ source 每个 tick 重载一次,`Interval` 档位被绕过(P1) | R-039 |
| **T26** | **GUI 手工烟测查出的两条首启动缺陷**:默认 data_root 推导成 `<home>/exam-lookup`(哪儿都不存在;上一轮的测试还把这个 bug 钉成了「正确行为」)· bootstrap 不建索引,把 `no such table: q` 透给用户 | R-048 |
| **T27** | **选项文本在建索引这一步被丢掉**:语料有、`Question.options` 有,但 `q` 表没有 options 列 ⇒ 练习页只能渲染写死的 A/B/C/D ⇒ 多选题没法答。schema 5 加列 + 迁移 + UI 渲染真实选项 | R-049 |
| **T28** | **练习页改成一页 5 道题**(用户提出:「每次只有一道题目有点少了」):`PRACTICE_PAGE_SIZE = 5`;状态从「当前这一题」改成**每题各选各的**(`picked`/`graded` 按题目 id 存);抽 `page_bounds` / `grade_page` 两个纯函数;「提交本页」只判**已作答**的题(没作答不算错);选项按真实文本竖排渲染 | R-050 |
| **T29** | **卡片页改成浏览模式**(用户提出:「界面怎么没有题目」):进页面先列前 32 张卡片,搜索框从「搜出东西」变成「筛选」;空态不再把「没有卡片」和「搜了没搜到」混为一谈 | R-060 |

### 2.2 本轮未完成(诚实清单)

只剩**一条**,且不是代码问题:

| Ticket | 状态 | 说明 |
|---|---|---|
| **T4c / N1 / N2** | ✅ **完成**(R-047) | 上一轮挂在「未能证伪 / 需跨文件 API 变更」的三项,这轮**逐一查清**:T4c(主题下拉框只给 option 打 `selected:` ⇒「↻」改了主题下拉框还显示旧值)与 N2(「全部清空」无二次确认 **且** 写盘失败被吞)都**证伪成功并已修**;N1(`use_navigator()` 在 onclick 里调)改成渲染期取,行为不变 |
| **app 切片审计** | ✅ **完成**(R-046) | 那个 subagent 三次被环境打断(1×429、2×auto-mode 安全检查),最后一次没留下笔记 ⇒ **由主会话自己读代码**完成。重点区域逐条核对:生产代码 0 处 unwrap/expect、锁顺序自洽、原子写与搜索执行器都有可执行测试。**未穷举**(几个 UI 页面只做了模式扫描) |
| **GUI 手工烟测** | ✅ **做完了** | 用户两次截图触发(R-048 / R-049):查出「首启动 DB 错误」与「选项文本被索引丢掉」两条**静态审计全都看不见**的缺陷,都已修并在真机验证。**按钮链路也点通了**:Settings →『重建索引』→ 用户的 4.4MB 索引库迁移到 user_version=5、1768/1768 行带上选项文本、练习页显示真实选项、顶栏「DB: 就绪 (1768 题)」 |
| **code-review 环节** | ✅ **完成(两轴)** | Standards 轴:7 条硬违规 + 15 条判断题 ⇒ 14 项已整改(R-045),判断题并进 §5.2b。Spec 轴:**无 scope creep、无「实现但实现错了」**,只留下 6 处文档失真,已全部修掉 |

> 唯一还「开着」的是 §5 的 22 条 —— 那些是**要用户拍板**的,不是没做完。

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
| 1 | **CJK + ASCII 混排查询召回异常** —— 现在**量化了**:语料里「CJK 与 ASCII 紧邻」的题 **275 / 1571 = 17.5%**;`mixed_token` 族 120 条查询里 **33 条**的期望题根本不在 top-N。**机制**:索引侧 `cjk_expand` 只在相邻 CJK 之间插空格,于是「中文abc」被索引成 `文abc` 这**一个** token;查询侧 `build_fts_term` 却把 CJK 与 ASCII **拆开**成两个 token ⇒ 拆开的那半个永远匹配不上,只剩「中」这一个字命中,分数 ≈ 0。**三条修法**:(a) 索引侧在 CJK↔ASCII 边界也插空格(要重建全部索引,且要 Python 侧同步);(b) 查询侧不拆,跟索引侧一致(纯 ASCII 召回会变差);(c) **查询侧做镜像变换** —— 把 ASCII 段**粘回**它前面的 CJK 字(「中文abc」→ `中 文abc`),让查询 token 与索引 token 同形,不改索引、不用重建。(c) 看起来最省,但它改的是**查询契约**,要与 Python 端对齐 ⇒ 仍属用户决策 | R-033 §2 · R-044 |
| 2 | **`stem_of` 不幂等**:忠实复刻了 Python 端 `solve.py::stem_of` 的分支逻辑,改它 = 改跨语言契约 | R-033 §1 |
| 3 | **`stem_exact` 抢先返回会让 FTS/LIKE 路径不再执行**:检索顺序是 stem_exact → FTS → LIKE,精确命中命中就**直接返回**,后面的路径不再跑。召回差分(`mirror` 轮 960 条查询)里 **12 条(1.25%)** 属于这一类 —— Python 命中了,Python 期望题在 Rust 的 top-N 里**没有**。改它 = 改检索语义 | R-044「FTS 遮蔽」节 |
| 4 | **Dioxus 版本未真正锁死**:`Cargo.toml` 写 caret `0.7.9`,lockfile 实解 `0.7.10`。R-004 记为「决策未落地」 | 上一轮 §8 |
| 5 | **CI 从未真跑过**:token 缺 `workflow` scope,根因需用户跑 `gh auth refresh -h github.com -s workflow` | 上一轮 §8 |

### 5.2 需要人工判断的结构性项(上轮已列,本轮未动)

| # | 事项 | 依据 |
|---|---|---|
| 6 | `state.rs` 职责发散(一个文件承担 settings / db / wrong_book / watcher / rebuild 锁) | 上轮 code review 结构性项 |
| 7 | 超大文件 / 超长函数(>800 行 / >50 行) | 上一轮 R-016 |
| 8 | `ui/ask.rs` 与 `ui/cards.rs` 81% 重复;`fixture_state` / `render_with_state` 在 4 处各抄一遍 | 死代码分片备注项 |
| 9 | `DbStatusBadge` 与 `DbStatusBanner` 两个近义组件并存 | 死代码分片备注项 |
| 10 | `Interval` 六档里只有一档在生产里用到 | 死代码分片备注项 |
| 11 | `search` / `search_cards` 与 `try_like` / `try_like_card` 的「cap + LIKE 编排」重复 | DU-04 |
| 12 | `SchedulerConfig` 只有一个旋钮、只有一个取值、只有测试在设 | UA-01 |
| 13 | Rust 的 `PUNCT_CHARS`/`stem_of` 与 `scripts/dump_banks.py` 的同名逻辑是**两语言两份**,已经漂移过一次 | DU-03 |
| 14 | `EngineError::other(format!(...))` 拍平了约 95 处错误类型,只有 10 处用了 `from_source` | engine 分片备注项 |
| 15 | 16 个 `pub` 项在 **binary crate** 里,`RebuildError` 从不跨到 UI | DC-09 |
| 16 | `crawl_cards.rs` 的 3 个 `#[allow(dead_code)]` serde sink + 一个带未读字段的 `RawMeta` | DC-08 |

### 5.2b 本轮 code-review(Standards 轴)提出、**判定为「需人工判断」**的项

| # | 事项 | 依据 |
|---|---|---|
| 17 | **两个新脚本超过仓库自己的 800 行上限**:`scripts/recall_diff.py` **1241 行**(新)· `scripts/parity_check.py` **1399 行**(基线 798 —— 那个脚本是**特意**压在上限下的) | Standards A5 / B10 |
| 18 | **本轮新增的 bank 过滤 SQL 有 5 处同款** `AND (? IS NULL OR src = ?)`(`search.rs:145,190,218,274,303`,其中 3 处是本轮 E-01/E-02 修的)—— 抽不抽公共片段? | Standards B1 |
| 19 | `SearchQuery.bank_filter: Option<String>`,而 `CLAUDE.md` 说 ID 由 `types.rs` 的 `BankId` newtype 统一 —— 该不该换成 newtype? | Standards B2 |
| 20 | `parity_check.py` 的「判红」规则有**两份**:`gate_passes()`(只被 `--self-test` 用)与 `main()` 里三个 mode 分支各自重写的判定。**本轮已逐条核对:两者今天等价** —— questions 模式的 CLI 路径六项全查(total==0 / pct>阈值 / order_mismatched / meta_mismatched / total_questions_problems / order_checked==0),cards 与 answers 模式各查 total==0 / pct>阈值 / structural,`structural` 也确实进了 `reasons` 而不只是打印。**风险是将来漂移**,不是现在有 bug。要不要合并成一份? | Standards B5 · 本轮核对 |
| 21 | `recall_diff.py` 的 `explain()` 收 **9 个位置参数**、其中 4 个裸 bool 总是成群出现,且 `like_expected` 与 `like_py_key` 是近似同义词 —— 传反了会**静默**污染结论 | Standards B9 |
| 22 | 新 Python 里的超长函数:`run_one_corpus` ~190 行 · `render_markdown` ~158 行 · `main` ~160 行 · `parity_check.self_test()` ~220 行(仓库自己的「>50 行」规则) | Standards B10 |

## 6. 本轮 DoD 达成情况

- [x] 每个落地的 ticket 的验收标准**实跑过**,输出贴进对应 `docs/reports/R-0NN-*.md`
- [x] 涉及门禁/退出码的改动,**9 条**「能让它红」的用例被实跑证明转红
      (E-01 / E-02 / E-03 / C-01 / C-02 / C-03 / C-04 / T7 卡片 / T8 答案)
- [x] `cargo test --locked --workspace` 全绿,测试数 248 → **275**
- [x] parity 门禁从「只比题目」扩到「题目 + 卡片 + 合并答案」,真实语料全绿
- [x] 新发现的缺陷落成 `docs/reports/` 条目(含复现步骤 + file:line):
      R-032 / R-033 / R-035 / R-038 / R-039 / R-040 / R-041 / R-042 / R-043 / R-044 / R-045 / R-046
- [x] 集成分支上跑一次 `code-review` —— **Standards 轴**(7 条硬违规 + 15 条判断题;14 项已整改,R-045)· **Spec 轴**(6 条残留均为文档漂移,已在本轮修掉;无 scope creep、无「实现但实现错了」)
- [x] §5 清单交付用户审核
