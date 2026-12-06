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

## 下次会话候选

1. `git merge --ff-only worktree-init-claude-md` —— 把 CLAUDE.md + `docs/agents/*` + HANDOFF 更新合回 main
   (⚠️ main 工作区的 `HANDOFF.md` 有未提交改动,merge 前先 `git checkout -- HANDOFF.md` 或先把它 commit 掉)
2. main 工作区那 28 个文件的 `cargo fmt --all` 纯格式化改动仍**未提交**,需单独 commit
3. `~/.git-hooks/pre-commit` 的 lefthook 路径已失效
   (`deepseek-harness/node_modules/.pnpm/lefthook-darwin-x64@2.1.9/...` 不存在)
   → 每次 commit 打印 `Can't find lefthook in PATH` 后 **exit 0**,pre-commit 门禁静默不跑
4. `check` skill 的 triage 模式写死 `~/www/AGENTS.md` + "Tang"(Matt 个人环境),本机没有 → 该模式不可用
5. graphify 未装:PyPI 包名是 **`graphifyy`**(不是 `graphify`),要求 Python **>= 3.11.5**,
   本机 `python3` 是 ServBay **3.9.22**、`~/.pyenv/shims/python3` 不存在 → 需先修 python(独立 venv)
   再 `pip install "graphifyy[chinese,mcp,watch,leiden]"`
6. 本仓库**没有** `.codegraph/` 索引 → codegraph MCP 对这里是空的,要用先 `codegraph init`

## 验收命令

```bash
cargo build --workspace
cargo test --workspace                                     # 129 passed (108 engine + 21 app)
cargo clippy --workspace --all-targets -- -D warnings     # exit 0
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
