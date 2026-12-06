# HANDOFF — exam-lookup-rs

**项目**:Rust + Dioxus 0.7.9 desktop,Python stdlib 题库迁移
**位置**:`/Users/hgxszhj/develop_software/exam-lookup-rs/`
**封盘**:v1.0 @ 2026-10-04 (commit cb175ae)
**数据源**(只读):`/Users/hgxszhj/x_videos-dowloads/exam-lookup/`
**GitHub**:https://github.com/hgxszhj-pixel/exam-lookup-rs(注意:是 pixel 账号,不是 hgxszhj)

## 当前状态

| 维度 | 数值 |
|---|---|
| Crates | engine (lib) + app (bin, Dioxus) + cli (bin) |
| Tests | **129 passed** (91 → 112 audit +9 → 121 watcher +2 → 123 watcher-restart +4 → 127 backoff +2 → 129 ssr,2026-10-12;2026-12-06 复跑确认 129 passed = 108 engine + 21 app) |
| Lint | cargo clippy --workspace --all-targets -- -D warnings exit 0(0 errors) |
| Build | cargo build --workspace exit 0 |
| 真实数据 E2E | 21 banks / 1760 Q / 1278 cards / rebuild 0.37s |
| Agent 上下文 | `CLAUDE.md`(2026-12-06 落档)+ `docs/agents/*`(issue tracker / triage labels / domain) |

## 已落档阶段

A 数据契约 · C 索引+FTS5+trigram · D 调度+缓存 · E Dioxus GUI ·
F 打磨 · H SettingsPage 数据根 + 真实数据 E2E ·
I divan 6 perf gates · I+ 主题实时预览 · I++ swatch 缩略图 ·
I+++ notify watcher 模块 · J 首启动 UX + 快捷键 · K 三篇 doc ·
**L 2026-10-12 audit round (3 reviewer 并行 → 12 fix steps)** ·
**M 2026-10-12 watcher→AppState 接入(SettingsPage 自动重建 toggle + 5 步集成)** ·
**M+ 2026-10-12 sync_watcher:data_root 变化时强制重启 watcher** ·
**N 2026-10-12 Scheduler::tick 失败 source 指数退避(防雪崩,R-007 配套)** ·
**O 2026-10-12 watcher.rs test 5 unused_mut 清理(clippy --all-targets 0 error)** ·
**P 2026-10-12 SettingsPage dioxus-ssr 结构化 render test(防 UI 回归)** ·
**Q 2026-10-12 dump_parity.sh 实际生成 — 1760 Q 0.00% diff(R-015)** ·
**R 2026-12-06 CLAUDE.md 落档(命令 / 架构 / 10 条关键不变量 / 测试约定)** ·
**S 2026-12-06 mattpocock-skills 全局插件 + 本仓库 agent 配置(docs/agents/*)**

报表:`docs/reports/R-001..R-015` + `R-COVERAGE.md` + `R-PERF.md` + **`docs/plans/2026-10-12-audit-fix.md`** + **`docs/plans/2026-10-12-watcher-integration.md`**
设计:`docs/architecture.md` + `docs/port-from-python.md` + `docs/engine-design.md`
Agent 配置:`CLAUDE.md` + `docs/agents/{issue-tracker,triage-labels,domain}.md`

## 关键文件

```
crates/exam-engine/src/lib.rs          — pub mod 清单
crates/exam-engine/src/index.rs        — JSON → SQLite 一次性 build + rebuild 边界
crates/exam-engine/src/search.rs       — FTS5 + trigram n-gram + query cap
crates/exam-engine/src/cache.rs        — 移除 unsafe impl Sync(已 Mutex 包)
crates/exam-engine/src/scheduler.rs    — Arc<Mutex<CacheStore>>(thread-safe)
crates/exam-engine/src/watcher.rs      — notify 文件 watcher (I+++)
crates/exam-engine/src/parse.rs        — cjk_expand + norm
crates/exam-engine/src/source/         — inventory 自动注册 + load_json_bounded
crates/exam-engine/benches/perf.rs     — divan 6 gates
crates/exam-engine/examples/smoke_realdata.rs — 真实数据 smoke
crates/exam-app/src/state.rs           — AppState (db + signals)
crates/exam-app/src/ui/settings.rs     — 数据根 + 主题 + DB 徽章
CLAUDE.md                              — Agent 说明书(命令 / 架构 / 关键不变量 / 测试约定)
docs/agents/issue-tracker.md          — issue tracker 口径(本地 .scratch/,非 GitHub Issues)
docs/agents/triage-labels.md          — 5 个 triage 角色字符串(默认名)
docs/agents/domain.md                 — 领域文档消费规则(单上下文)
```

## 2026-10-26 平台培训文档清单（新增资料源）

**数据源**：知学云 `kc.zhixueyun.com` 本人账号「我的学习」——223 门课程 / 229 个文档 / 合计约 1.29 GB
**产物**：`docs/platform-training-docs.md`（按专业分组的清单）+ `platform-training-docs.json`（机器可读）
**抓取**：`zhixueyun-kc-video` 技能新增 `scripts/kc_docs_collect.py`（`preview-new` → 公开 CDN `/document/<hash>.<ext>`，GET 免鉴权）
**口径**：专业分类是按文件名+课程名关键词打分，属本仓库整理口径，非平台官方分类
**未做**：不下载正文、不入库（清单只给地址）；若要进 FTS 索引，下一步是把 pdf/docx 转文本后走既有 source 注册

## 2026-10-12 Audit Round 摘要

3 reviewer 并行 (correctness / security / quality) → 12 fix steps 落地,见 `docs/plans/2026-10-12-audit-fix.md`。
**PR**:#1 OPEN @ `audit-fix-2026-10-12` branch(commits `2403a7d` fix + `6b597ac` docs + `cb06828` handoff)。
**Author**:hgxszhj-pixel(本机 git user.name,只影响本 repo 不动 global)。

修复总览:P0 unsafe Sync → Mutex;P1 caps(query 4096B / JSON 64MiB / data_root canonicalize);P1 observability(tracing + spans);P3 test coverage(cjk_expand / watcher / rebuild)。

**NO-OP / SKIP**:
- 2.3 IndexBuilder DRY(三方法组合无重复)
- 2.4 CLI main 拆分(pure readability,Rule 3 范围外)
- 3.4 Scheduler::tick backoff(feature 未实现,等 TDD 红再做)

**测试驱动发现的契约**(已写进 test doc):
1. `rebuild` fail-fast(source 失败不 graceful 容错,`populate` 用 `?` 短路)
2. `stats.questions` / `stats.cards` 是输入计数,非 DB 行数(DB 真实行数需 `b.stats()`)

## 2026-10-12 Phase M:Watcher 接入 AppState 摘要

`I+++` 阶段的 `DataRootWatcher` 是 engine 的独立 primitive,本轮把它接入 GUI:

**架构决策(4 问)**:
1. **线程位置**:`AppState.watcher: Mutex<Option<JoinHandle<()>>>` — 线程长驻,Drop = 线程继续跑直至 enabled=false
2. **并发保护**:`AppState.rebuild_lock: Arc<Mutex<()>>` + `rebuild_index` 改用 `try_lock` — 防 watcher + 按钮 + bootstrap 三方同时跑
3. **启停模式**:`watcher_enabled: AtomicBool` 开关,消费线程 `rx.recv_timeout(500ms)` 循环,关闭最迟 500ms 内退出
4. **持久化**:`AppSettings.auto_rebuild: bool` 字段,`RawSettings` `#[serde(default)]` 兼容老 JSON

**5 步集成**:
- Step 1: `AppSettings.auto_rebuild` + `RawSettings` 字段 + 2 test
- Step 2: `AppState` 3 字段 + `ensure_watcher` / `stop_watcher` / `rebuild_index.try_lock` + 3 test
- Step 3: SettingsPage 加 checkbox 卡片(实时启停 + 状态文字)
- Step 4: `bootstrap_from` 公开 + 启动时按 saved auto_rebuild 启 watcher + 3 test
- Step 5: 本 HANDOFF + memory 同步

**测试**:118 → 121(+3)

**踩坑**:
- Dioxus `use_signal` 初始化时加 `mut` 但暂未用 → 后续用时再移除或 `#[allow(unused_mut)]`,不要"先 mut 后不加用"
- `state` 在多 closure 中共享需 `.clone()`(AppState derives Clone,Arc 字段代价小)
- `DataRootWatcher` 必须由消费线程持有(`Drop` 即停 OS watcher),不能放 handle slot
- `mpsc::Receiver::recv_timeout` 取 `&self`,消费线程不需要 `mut watcher`

## 2026-10-12 Phase M+:sync_watcher(data_root 变更时强制重启)

**问题**:Phase M 启的 watcher 监听 data_root_A;用户改路径到 B,保存后旧线程仍在监听 A,事件丢失。
**根因**:`ensure_watcher` 幂等(`is_some → no-op`),不会因为 settings 变化而重启。
**修法**:`AppState::sync_watcher(enabled: bool)` — enabled=true 走 `stop + ensure`(强制重启),enabled=false 走 `stop`。
**集成**:SettingsPage 保存按钮在 `state.settings = new_settings` 之后调 `state.sync_watcher(new_settings.auto_rebuild)`,保证监听路径与 settings 对齐。
**Test**:123 = 121 + 2(sync_watcher_restarts_after_data_root_change / sync_watcher_disabled_stops_running)。

## 2026-10-12 Phase N:Scheduler::tick 失败 source 指数退避**问题**:Audit 3.4 标 NO-OP — 失败 source 当前每 tick 都重试,雪崩风险。
**修法**:`ScheduleEntry` 加 `attempts: u32` + `next_retry_at: Option<i64>`。
- 失败 path:`attempts++` + `next_retry_at = now + next_backoff_secs(attempts)`
- 成功 path:`attempts = 0` + `next_retry_at = None`
- `due_indices` 顶部:`now < next_retry_at → continue` 防重试
- backoff 序列:5, 10, 20, 40, 80, 160, 300(MAX 封顶;5s 基线覆盖 Interval::Test=1s 跳过 ≥5 tick)
- `next_backoff_secs` 纯函数 + 单测覆盖 1/2/3/4/7/1000 attempts

**Test**:127 = 123 + 4
- `tick_does_not_retry_failed_source_within_backoff_window` — 3 tick 在窗口内,counter=1
- `tick_retries_failed_source_after_backoff_window_expires` — t+6 后重试,counter=2
- `tick_success_clears_backoff_state` — flaky source 转 OK 后 attempts=0
- `next_backoff_secs_grows_then_caps` — 指数递增 + MAX 封顶 + 极端 attempts 不 overflow

**Commit**:`0b59024`

**踩坑**:
- `clippy::unnecessary_cast` — `BASE_BACKOFF_SECS as i64` 多余(const 已是 i64);直接 `BASE_BACKOFF_SECS.saturating_mul(...)`
- `cargo clippy --all-targets -- -D warnings` 5 个 pre-existing warnings 在 `watcher.rs:78/111/136/161/185` 的 `let mut watcher`(audit round 未修,test target 专属,非本 PR 范围)
- `1i64 << shift` 必须 `min(20)` 否则 `attempts > 64` 时 UB;saturating_sub + min 双保险

## 2026-10-12 Phase Q:dump_parity.sh 实际生成(R-015)

**目的**:Audit 计划 #3 — Python `qbank.py` dump vs Rust `exam-cli dump` 输出 parity 校验。
**数据源**:`/Users/hgxszhj/x_videos-dowloads/exam-lookup`(21 banks / 1760 Q / 1278 cards)。

**结果**:
- Python:1760 questions (1 source `json_banks`,21 banks)
- Rust:1760 questions (2 sources `json_banks` + `crawl_cards`)
- diff:6 行 ≈ 0.00% → ✅ parity OK (≤ 1%)

**唯一差异**:Rust 多 1 source key `crawl_cards: {"保密公开题-问答": {meta:null, questions:[]}}`(空 source,数据迁移未完成)。
**根因**:Python `dump_banks.py` 只 `glob('banks/*.json')`,Rust 全 source registry 都输出。**不是 bug**,是采样范围差异。
**收口**:差异来源已记录,无需修代码(改任一方都是过度工程)。Report:`docs/reports/R-015-dump-parity.md`。

## 2026-10-26 资料库改 SQLite 主库（Python 侧）

- 决策与实测:`~/x_videos-dowloads/exam-lookup/DATA_FORMAT.md`
- 主库:`exam-lookup/jr/out/docs.sqlite`(13.6 MB,schema v1,187 条清单 / 177 条有正文 / 2,772 chunk)
- 冷启动 531 ms → 6 ms,增量更新 整库重建 → 32 ms/篇,答题准确率同语料下不变(43/62)
- 快照导出口:`exam-lookup/jr/out/docs_export.json`(带 schema_version);`docs/platform-training-docs.*` 仍是人读/Rust 侧清单,本次未覆盖
- 本仓库无代码依赖该清单(`grep` 仅命中 docs 与 HANDOFF),无需改动

## 2026-12-06 CLAUDE.md + Agent skills 接入

**背景**:本会话跑完 `/init`(写 CLAUDE.md)+ 把 `mattpocock/skills` 全局装成插件 + 按插件 README 的
step 2 跑 per-repo setup。

**1. CLAUDE.md 落档**

内容:常用命令(build / test / clippy / fmt / 单测 / bench / smoke / parity / CLI / GUI)、
三 crate 架构图 + `exam-engine` 模块边界表、`inventory` source 注册表模式、
**10 条关键不变量与坑**、新增 source 的 5 步、测试约定(inline `#[cfg(test)]` + `dioxus-ssr` 结构化断言)、
`R-0NN` 报表约定。刻意不写 README 已有的东西,不重复靠读文件就能得的清单。

**2. mattpocock-skills 全局插件**

```bash
claude plugin marketplace add mattpocock/skills
claude plugin install mattpocock-skills@mattpocock     # → mattpocock-skills@mattpocock v1.3.2
```

27 个 skill,scope=user,**自更新**(`claude plugin marketplace update mattpocock`)。always-on ~1,255 tok/session。

**3. 修掉 4 处断链**(装之前本地手工拷贝是"半套",调用目标不存在):

| skill | 缺失依赖 | 处理 |
|---|---|---|
| `grill-me` | `grilling` | 插件补齐 |
| `tdd` | `codebase-design` / `code-review` | 插件补齐 |
| `improve-codebase-architecture` | `codebase-design` / `domain-modeling` / `grilling` | 插件补齐 |
| `check` | `references/persona-catalog.md` + `scripts/run-tests.sh` | 从 `~/.agents/skills/omc-learned/check/` 补回 |

**4. 去重**:本地 `~/.claude/skills/` 里 6 个同名旧版(`tdd` `grill-me` `grill-with-docs`
`improve-codebase-architecture` `setup-matt-pocock-skills` `triage`)**移到**而非删除:
`~/.claude/skills-backup/mattpocock-stale-2026-12-06/`。旧版读 `CONTEXT.md`,上游已改 `GLOSSARY.md`。
另 20 个 `source-command-*`(老 Source CLI 迁移版)同样移到
`~/.claude/skills-backup/source-command-2026-12-06/`。
两个备份目录都不在 `~/.claude/skills/` 下,不会被自动加载;`mv` 回去即可恢复。

**5. per-repo setup**(issue tracker = 本地 `.scratch/`,triage 标签用默认名,single-context):
写 `docs/agents/{issue-tracker,triage-labels,domain}.md` + CLAUDE.md 末尾加 `## Agent skills` 段。

**踩坑**:
- 选 GitHub Issues 的话本机 `gh` **未认证**(`gh auth login` 没跑过),所有 `gh issue` 命令都会失败
  → 本次按用户决策改用本地 `.scratch/`,零依赖零认证
- 插件 skill 走 `mattpocock-skills:<name>` 命名空间;**本会话启动时已加载的 skill 列表不含它们**,
  要**重开 session** 才可见
- 插件安装走 marketplace(`claude plugin marketplace add mattpocock/skills`),不是 `~/.claude/skills/` 手工拷;
  手工拷的版本不会自更新,且容易漏 `references/` `scripts/` 子目录(本机 `check` 就漏了)

## 2026-12-06 晚:Agent skills 扩容 + 门禁修复 + memory 落地

**背景**:用户转了两条 X 帖子(Claude Code Skill Top 10 / Boris Cherny 28 分钟演讲),要求
「结合本地已装环境,给出该装哪些 skill 的列表」,并按建议执行。

**1. 新装插件**(全部走 marketplace,自更新)

| 插件 | 版本 | 来源 | 内容 |
|---|---|---|---|
| `mattpocock-skills@mattpocock` | 1.3.2 | `mattpocock/skills` | 27 skill(上一轮已装) |
| `superpowers@superpowers-dev` | 7.0.2 | `obra/superpowers` | 15 skill |
| `document-skills@anthropic-agent-skills` | 1.0.0 | `anthropics/skills` | pdf / docx / pptx / xlsx |
| `ponytail@ponytail` | 5.3.3 | `DietrichGebert/ponytail` | 6 skill + 3 hook(见第 8 节) |
| `ui-ux-pro-max@ui-ux-pro-max-skill` | 2.15.0 | `nextlevelbuilder/ui-ux-pro-max-skill` | 7 skill + 10 MB 设计数据库 |

superpowers 补齐了本地缺的:`verification-before-completion`(跑测试再宣称完成)、
`writing-plans` / `executing-plans`、`subagent-driven-development`、`dispatching-parallel-agents`、
`using-git-worktrees`、`finishing-a-development-branch`、`requesting/receiving-code-review`。

**2. 去重**:本地同名旧版移到 `~/.claude/skills-backup/`(三个目录,均不在 `~/.claude/skills/` 下,
不会被自动加载;`mv` 回去即可恢复):
- `mattpocock-stale-2026-12-06/` — tdd / grill-me / grill-with-docs / improve-codebase-architecture / setup-matt-pocock-skills / triage
- `superpowers-stale-2026-12-06/` — brainstorming / systematic-debugging(手工拷的 superpowers 原版)
- `source-command-2026-12-06/` — 25 个老 Source CLI 迁移版

**3. 修好 pre-commit 门禁**(Boris Tip 5「给 Claude 一个检查自己工作的方式」)

根因:`~/.git-hooks/pre-commit` 委托给一个已不存在的 lefthook 二进制 → 打印
`Can't find lefthook in PATH` 后 **exit 0** → 门禁静默不跑。
再往下一层:**提交态的代码本来就不是 rustfmt 干净的**(`cargo fmt --check` 1074 行 diff),
这正是那 28 个文件的 fmt 改动一直没人提交的原因。

修法:
- 新增 `.githooks/pre-commit`:`cargo fmt --all --check` + `cargo clippy --workspace --all-targets -- -D warnings`;
  无 staged `.rs` 改动时跳过;`SKIP=1` 可绕过。测试不进 hook(冷 target 编译太慢),留在手工门禁 + CI
- 把 `cargo fmt --all` 的格式化结果**提交了**(commit `1c3112e`),格式化后 129 tests 全绿
- ⚠️ **还需用户手动执行一次**(harness 不允许 worktree 会话改共享 checkout 的 git config):
  ```bash
  cd /Users/hgxszhj/develop_software/exam-lookup-rs
  git config core.hooksPath .githooks    # repo-local,覆盖全局失效的 lefthook 路径
  ```

**4. 目录级 CLAUDE.md**(Boris Tip 6「嵌套文件按需加载」)
新增 `crates/exam-engine/CLAUDE.md`:engine 专属的模块边界表 + 5 个坑 + 新增 source 流程。
根 `CLAUDE.md` 只留跨 crate 的部分 → 改 exam-app 时不再加载 engine 细节。

**5. 项目 memory 落地**(Boris Tip 8 的 `#` 记忆快捷方式)
本项目 memory 目录之前是**空的**。已写入 4 条环境事实(非代码可推导的那种)+ `MEMORY.md` 索引:
- `claude-worktree-baseref-points-at-audit-branch.md` — EnterWorktree 默认 baseRef=fresh,
  分支自 origin 的默认分支(**不是 main**)
- `gh-cli-is-not-authenticated.md` — gh 未认证 → issue tracker 只能是本地 `.scratch/`
- `python-env-is-3-9-with-broken-pyenv-shim.md` — python3 = ServBay 3.9.22 + CA 坏 + pyenv shim 不存在
  → 挡掉 `graphifyy`(要 ≥3.11.5)和 `mempalace` MCP
- `exam-lookup-rs-verification-gate.md` — 4 条验收命令 + 门禁失效的根因

**6. 调研但未装**(Top 10 里剩下几个,判断为不装或暂缓)

| repo | 判断 | 理由 |
|---|---|---|
| `affaan-m/ECC` | ❌ 不装 | 328 skill + 72 agent + hooks runtime + MCP 配置;官方 README 自述"Do not stack install methods";与已有 110+ skill 冲突面过大,且 README 警告 MCP 全开会把 200k 窗口压到 ~70k |
| `JuliusBrussee/caveman` | ❌ 暂不装 | SessionStart/SubagentStart hook 会**改掉 agent 读所有工具输出的方式**(日志/diff/JSON/测试输出在模型读到前被裁剪)+ 本地代理 + `caveman learn` 读磁盘上的 agent 历史。是换 agent 的眼睛,不是加技能。收益真实(它 benchmark 含 Rust,code 读写省 34.3% 成本)但副作用要先想清楚 |
| `DietrichGebert/ponytail` | ✅ 已装 5.3.3 | 跟全局 AGENTS.md 同一套哲学(它 README 原话:"never cut validation, error handling, security, or accessibility")。`ledger` 已关 → 不写成本台账;`webhookUrl` 空 → 零外发。默认模式设 `off`(见第 8 节) |
| `nextlevelbuilder/ui-ux-pro-max-skill` | ✅ 已装 2.15.0 | 80 styles / 194 palettes / 74 font pairings / 25 charts + accessibility 规则(stack 无关那部分正好补 exam-app 的主题系统)。⚠️ 23 个 stack 指南里**没有 Rust/Dioxus**(有 JavaFX / PySide6 / WPF / WinUI / Avalonia / Uno);需要 python3 跑 `uipro` |
| `Graphify-Labs/graphify` | ⏳ 暂缓 | skill 已在本地,但 PyPI 包 `graphifyy` 要 python ≥ 3.11.5,本机 3.9.22 → 先修 python |
| `multica-ai/andrej-karpathy-skills` | ⏳ 可选 | 只有 1 个 skill `karpathy-guidelines`;全局 AGENTS.md 已覆盖其大部分;GitHub 无 SPDX license,2026-04-20 后没再更新 |

**7. `hsynozdamar-byte/claude-skills-edited` 调研**(用户中途问的)

63 star,2026-10-14 建仓后**再没更新过**;无 `.claude-plugin/` → 只能手工拷,不自更新。
本质是**二次分发的策展合集**:59 个公开 skill + 6 个 subagent,来自 ~30 个上游仓
(addyosmani/web-quality-skills、anthropics/skills、coreyhaines31/marketingskills、
vercel-labs/agent-skills、mattpocock/skills、wshobson/agents …),每个 skill 目录带 `SOURCE.md`
标注原作者/许可,另有 `THIRD-PARTY-NOTICES.md`。

它真正有价值的是**手法**不是内容:
1. **描述压到 < 200 字符** —— Claude Code 的 skill 描述有体积预算,描述太长会把别的 skill 挤出可选列表。
   用户本地 ~110 个 skill 的描述普遍偏长(`pua` 那条有 20 多个触发短语)→ **这才是该抄的**
2. 长 MUST/NEVER 清单 → 具体默认值 + 决策规则,细节挪进 `references/`
3. 无出处的统计数字删掉或标注「undated」,死链清理
4. agency-agents 的 persona 改写成 Claude Code subagent(kebab-case 名、工具白名单)

内容层面按相关性筛过:59 个里 ~30 个是营销/移动端/React 专用(`ai-seo` `aso` `cro` `paywalls`
`gsap-core` `magic-ui` `shadcn` `text-to-lottie` `app-store-screenshots` `appllama-*` …),对一个
Rust + Dioxus 题库桌面 app 没用。真正相关的只有 `accessibility` `core-web-vitals`
`better-*` 系列(jakubkrehel,8 个)`frontend-design` `impeccable` `design-review` 等,
而 `find-skills` / `web-design-guidelines` / `grill-me` / `grilling` / `writing-for-agents` 用户已经有了。
`impeccable` 首次运行会下载上游二进制 → 不装。

## 2026-12-06 末:ponytail + ui-ux-pro-max 装完(踩坑记录)

**8. ponytail 的 hook 逐行审计 + 默认模式设 `off`**

装之前把 3 个 hook 的源码读了(`hooks/claude-codex-hooks.json` + 4 个 js):

| hook | 事件 | 实际行为 |
|---|---|---|
| `ponytail-activate.js` | SessionStart(startup/resume/clear/compact) | ①写 `~/.claude/.ponytail-active` 标志文件 ②**把 ponytail 整套规则当隐藏上下文注入** ③跑 `ponytail-map.js`(3s 超时)生成"代码库地图" ④检测 statusLine 没配 → **主动让 Claude 去改用户的 `settings.json`** |
| `ponytail-subagent.js` | SubagentStart | 同样往每个 subagent 注入 |
| `ponytail-mode-tracker.js` | UserPromptSubmit(每轮) | 追踪 `/ponytail lite\|full\|ultra` 与 "stop ponytail" |

结论:**默认 `full` 模式对这台机器是净负**。ponytail 的规则集和用户全局
`/Users/hgxszhj/AGENTS.md` **是同一套东西**(ponytail 自己的 fallback 注释就写着
"the same rules as AGENTS.md")。装上 = 每个 session 白白多注入一份英文版,
而且两份措辞略有差异 → 规则漂移。代码库地图虽然好,但本仓库只有 3 个 crate,
根 `CLAUDE.md` 已经把模块边界写死了,地图的边际价值有限。

→ **默认模式设 `off`**:6 个 skill 变成**按需调用**(`/ponytail-audit` `/ponytail-debt`
`/ponytail-review` …),每轮 0 额外上下文、0 额外进程。
`ponytail-debt`(把 `shortcut:` 注释收成债务台账)和 `ponytail-audit`(全仓审计:
bug/安全/并发/缺测试/性能)是真**增量**,不跟已有 skill 重叠。

数据外发已查实(`hooks/band/register.tsx`):
- `options.ledger !== false` 才写 CSV → 装时 `--config ledger=false` 已关,
  `~/.config/ponytail/band/<project>.csv` **不会生成**
- `if (url !== '')` 才发 webhook → `webhookUrl` 默认空 → **零网络外发**
- `webhookToken` 是 sensitive 字段,不落 settings 文件

⚠️ **还需用户手动执行一次**(harness 的安全检查拒绝了 worktree 会话写 `~/.claude/`
和 `~/.config/` 之外的路径,`mkdir ~/.config/ponytail` 也被拒):
```bash
# 二选一 —— 让 ponytail 默认不注入规则集
mkdir -p ~/.config/ponytail && printf '{\n  "defaultMode": "off"\n}\n' > ~/.config/ponytail/config.json
# 或者走环境变量(ponytail-config.js 里优先级最高)
# 在 ~/.claude/settings.json 的 env 段加:"PONYTAIL_DEFAULT_MODE": "off"
```
想常开(含代码库地图)时把 `off` 改成 `full`,或直接 `/ponytail full`。

**9. ui-ux-pro-max 的 skill 目录是 `.claude/skills/`,不是 `skills/`**

第一次按 ponytail 的样子 `--sparse .claude-plugin skills` → marketplace 加成功了,
但 `plugin.json` 写的是 `"skills": "./.claude/skills/"`,**那个目录没被 checkout** →
插件装上了但**一个 skill 都没有**(`.claude/` 目录压根不存在)。装完必须验:
```bash
ls ~/.claude/plugins/cache/ui-ux-pro-max-skill/ui-ux-pro-max/2.15.0/.claude/skills/
```
正确解法两条:
- `--sparse .claude-plugin .claude/skills` → 但本机这条**失败**
  (`git read-tree after sparse-checkout failed`),HTTPS 也超时("Operation too slow")
- **最终解法:codeload 整包下载 + 本地路径注册**
  ```bash
  curl -sL -o /tmp/mp/uipro.tgz https://codeload.github.com/nextlevelbuilder/ui-ux-pro-max-skill/tar.gz/refs/heads/main
  tar xzf /tmp/mp/uipro.tgz -C <dir>
  claude plugin marketplace add <解出来的目录>
  claude plugin install ui-ux-pro-max@ui-ux-pro-max-skill
  ```
  ⚠️ 代价:**本地路径注册的 marketplace 不会自更新**,GitHub 上有新版要手动重下重装。

**10. 本机 GitHub 链路的三个坑**(这轮踩全了)
1. `claude plugin marketplace add owner/repo` 内部是**完整 git clone** → 本机慢到超时。
   救法:`--sparse <paths>` 走 sparse-checkout,ponytail 就是这么成功的
2. codeload 整包下载会被截断(`gzip: unexpected end of file`)→
   `curl -C -` **续传不被支持**(服务端返回 "doesn't support byte ranges",exit 33)→ 只能重下
3. GitHub REST API **未认证 60 次/小时**,调研一轮就打满 → 之后只能等 reset
   (`curl api.github.com/rate_limit` 看 `.rate.reset`)

## 下次会话候选

1. `git merge --ff-only worktree-init-claude-md` —— 把 CLAUDE.md + `docs/agents/*` +
   `.githooks/` + `crates/exam-engine/CLAUDE.md` + fmt 提交 + HANDOFF 更新合回 main
   (⚠️ main 工作区的 `HANDOFF.md` 与 26 个 `.rs` 有未提交改动,merge 前先
   `git checkout -- HANDOFF.md crates/` 或先把它们 commit 掉)
2. `git config core.hooksPath .githooks`(在主 checkout 执行一次)—— 之后 pre-commit 才真正生效
3. `~/.claude/settings.json` 可选加两块(Boris Tip 1/7):
   - `permissions.allow` 预批准 `cargo test/build/clippy/fmt`、`git status/log/diff`、`rg`
     —— 现在**一条 allow 规则都没有**,每条 bash 都要人点
   - `permissions.deny` 锁死 `rm -rf`、`git push --force`、`git reset --hard`
   - `worktree.baseRef: "head"` —— 修「新 worktree 从 origin 默认分支而不是 main 拉」的 bug
4. `~/.claude/settings.json` 里 5 个 MCP server 全开着(codegraph / mempalace / camoufox-reverse /
   js-reverse-mcp / cua-computer-use)—— ECC 的作者提醒过「MCP 全开会吃上下文」,而且
   **mempalace 起不来**(pyenv shim 不存在)、另外三个是逆向工程用的,日常写 Rust 用不上
5. `~/.claude/settings.json` 里有 minimax 的 API token(文件权限 600,没问题,别提交进仓库)
6. 本仓库**没有** `.codegraph/` 索引 → codegraph MCP 对这里是空的,要用先 `codegraph init`
7. graphify 要先修 python(独立 3.11+ venv)再 `pip install "graphifyy[chinese,mcp,watch,leiden]"`
8. **ponytail 默认模式设 `off`**(见第 8 节末的命令)—— 不设的话它每个 session 都往上下文里
   注入一份跟全局 AGENTS.md 重复的英文规则集;另外它会主动让 Claude 去改 `settings.json`
   加 statusLine 徽章。ui-ux-pro-max 是**本地路径 marketplace**,不会自更新,GitHub 出新版要手动重装

## 验收命令

```bash
cargo build --workspace
cargo test --workspace                                     # 129 passed (108 engine + 21 app)
cargo clippy --workspace --all-targets -- -D warnings     # exit 0
cargo fmt --all --check                                    # 现在 exit 0(2026-12-06 起)
cargo run --package exam-engine --example smoke_realdata
# 单测 / 单模块
cargo test -p exam-engine rebuild_is_idempotent
cargo test -p exam-engine -- --exact index::tests::rebuild_is_idempotent
cargo test -p exam-app --lib ssr_tests
# bench(6 gate,R-PERF 阈值)
cargo bench --bench perf
# CLI smoke
cargo run --bin exam-cli -- load --source json_banks --data-root /tmp/nonexistent_xxx
cargo run --bin exam-cli -- load --source json_banks --data-root /tmp/.
```
