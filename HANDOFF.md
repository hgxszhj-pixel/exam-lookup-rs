# HANDOFF — exam-lookup-rs

**项目**:Rust + Dioxus 0.7.9 desktop,Python stdlib 题库迁移
**位置**:`/Users/hgxszhj/develop_software/exam-lookup-rs/`
**封盘**:v1.0 @ 2026-10-04 (commit cb175ae)
**当前工作分支**:`audit-2026-11-20` @ `68a2156`(2026-11-20 通读全项目轮的整合分支;本地,**推不上去** —— 见「CI workflow 推不上去」)
**基线**:`worktree-audit-fix-2026-11-04` @ `f4735c7`(含 CI workflow + 工具链锁 + R-016 审计)
**数据源**(只读):`/Users/hgxszhj/x_videos-dowloads/exam-lookup/`
**GitHub**:https://github.com/hgxszhj-pixel/exam-lookup-rs(注意:是 pixel 账号,不是 hgxszhj)

## 当前状态

| 维度 | 数值 |
|---|---|
| Crates | engine (lib) + app (bin, Dioxus) + cli (bin) |
| Tests | **309 passed** (engine 205 + app 91 + cli 13;**0 项 `#[ignore]`** —— T4a 钉住的 6 条已知缺陷本轮全部转成常跑用例并通过)— 历史:91 → 112 audit +9 → 121 watcher +2 → 123 watcher-restart +4 → 127 backoff +2 → 129 ssr(2026-10-12)→ 153 审计修复轮 +24(2026-11-04)→ 173 门禁真接线 +20(2026-11-04)→ 176 判题抽纯函数 +3(2026-11-13)→ 248 通读全项目轮 +72(2026-11-16)→ 268 通读全项目轮 +20(2026-11-20)→ 272 R-040 引擎清理 +4(2026-11-20)→ 283 T28 练习页一页 5 道 +2 · T29 卡片页浏览模式(2026-11-21)→ 301 通读全项目轮 +18(2026-11-25)→ **309 同轮续作 +8(2026-11-25:U7 比值门禁 +3 · U5 点击链路 +4 · 前一轮分项和本身少记 1)** |
| Lint | cargo clippy --workspace --all-targets --locked -- -D warnings exit 0(0 errors) |
| Build | cargo build --workspace --locked exit 0 |
| fmt | `cargo fmt --all -- --check` **exit 0**(⚠️ 2026-11-16 之前**提交态跑不过** —— 旧的 28 个脏文件是 rustfmt 重排,本轮已按 T18 一次性 `cargo fmt --all` 落地) |
| perf 门禁 | `cargo bench --locked -p exam-engine --bench perf` exit 0;**2026-11-25 起机器无关**:比值判据(`prod / RETURNING 对照 ≤ 0.85`,抓已知回归)+ 绝对阈值 **35 ms × 机器速度系数**(兜住慢机器,系数夹在 [0.5, 4.0])—— 见 R-057 |
| 真实数据 E2E | Rust 索引 **22 banks / 1768 Q / 1278 cards / 0 errors**;Python `json_banks` 侧 17 banks / 1768 Q → 题目级 parity **0/1768(0.00%)**;**卡片 0/1278 · 合并答案 0/193** |

## 2026-11-20/21 通读全项目轮 —— 分支与落地方式

**分支**:`audit-2026-11-20`(基线 `blind-spot-hunt-2026-11-16` @ `5e9a845`),31 个 commit,
**全部 ticket 已落地**(计划文件 `docs/plans/2026-11-20-full-project-audit.md` 的诚实清单已清空)。
本轮报告:R-032 ~ R-047(13 份)。

**落地需要用户先跑一条命令**:

```bash
gh auth refresh -h github.com -s workflow     # ← 缺 workflow scope,任何带 CI workflow 的分支都推不上去
git push origin audit-2026-11-20
gh pr create --base main --title "通读全项目轮:16 处缺陷修复 + 门禁补强"
```

**为什么必须先修 token**:`.github/workflows/ci.yml` **只存在于本地分支,远端任何分支都没有它**
(`git ls-tree origin/main .github/workflows/` 为空)⇒ 推任何带它的分支都会被远端以
「OAuth App 无 workflow scope」拒掉。`main` 目前的 HEAD 不含该文件,所以**现在**还能推 main ——
一旦把本分支合进 main,main 也会变得推不上去(直到 scope 修好)。这就是本轮**没有**直接合 main 的原因。

**合 main 时只会有一处冲突**:`CLAUDE.md`(两边都是「新增」)。取**分支那份**(它是按新基线重写的,
含 275 tests / 9 子命令 / parity 三维度等事实)。其余 87 个文件自动合并。

**本轮修掉的 16 个缺陷**(每个都有「能让它红」的实跑证明):E-01/E-02(bank 过滤失效)· E-03(调度器绕过
Interval 档位)· E-04(banks 口径不一)· E-05(`last_rebuild_at` 存的不是 ISO-8601)· E-06(时间戳溢出)·
E-07(`build_with_source` 跳过迁移 → 旧库 0 题却返回 Ok)· E-09/E-10/E-11 · C-01[P0](parity 门禁对
「整个题库文件读不出来」完全失明)· C-02(CLI 退出码恒 0)· C-03(perf 门禁的 build_index bench 无自证 ⇒
空索引反而更快、门禁刷绿)· C-04(顺序维度谎报)· T4c(主题下拉框显示旧主题)· N1(`use_navigator()` 在
onclick 里调)· N2(清空无二次确认 + 写盘失败被吞)· T7/T8(卡片与答案合并第一次有差分覆盖)· T9(召回差分基线)·
T11(proptest)· T22a/T22b(死代码)· T20/T21(文档漂移两轮)。

**留给用户拍板的 22 条**在计划文件 §5(含 R-033 的 17.5% 影响面与三条修法、stem_exact 遮蔽 1.25%、
两个超 800 行的脚本)。

## 2026-11-24/25 通读全项目轮 —— 分支与落地方式

**分支**:`audit-2026-11-24`(基线 `audit-2026-11-20` @ `4050ffe`)。
**计划与台账**:`docs/plans/2026-11-24-full-project-audit.md` —— U1~U9 逐条标注
完成 / 部分 / 未做,末尾有「**本轮没有做到的**」诚实清单。
**报告**:`docs/reports/R-051` ~ `R-062`。

| 票 | 报告 | 一句话 |
|---|---|---|
| U2 UI 去重 | R-051 | `ui/ask.rs` 与 `ui/cards.rs` 354 → 142 行(150 行逐字重复消除);4 页 SSR HTML 字节级一致 |
| U6 CLAUDE.md 刷新 | R-052 | 87 条断言逐条核对,13 处修、11 处补;新增「怎么自己重数测试」 |
| U4 engine 收口 | R-053 | **94 处** `EngineError::other(format!(...))` 转成类型化错误;bank 过滤片段归一;11,295 行结果集快照逐字节一致 |
| U3 判红规则一份化 | R-055 | parity 门禁的判红规则收成**一份**(`scripts/parity_gate.py`);--self-test 与真实语料输出逐字节一致 |
| U9 测试不碰用户数据 | R-056 | app 测试不再读写真实错题本;错题本损坏不再只写日志、给用户看 |
| U7 perf 门禁机器无关 | R-057 | **比值判据**(机器无关)+ 机器速度系数;`scripts/perf_gate_red_test.sh` 证明门禁能红 |
| U5 GUI 点击链路 | R-062 | 「点击 → 后台线程 → 结果回 UI」抽成 `background::run_in_background`,4 条测试;顺带修掉一个会炸掉 UI 事件回调的 panic 路径 |

⚠️ **仍未做的**见计划文件的「本轮没有做到的」一节:U1(app crate 穷举审计)、
U3(两个脚本拆到 800 行以下)、U5 的 **DOM 事件派发**那一半(公开 API 走不到,R-062 §4)。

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
**Q 2026-10-12 dump_parity.sh 实际生成 — 1760 Q 0.00% diff(R-015)**
**R 2026-11-04 审计修复轮 — 9 项 P0/P1/P2 修复落地(P0-1/P0-2/P1-1/P1-2/P1-3/P1-4/P2-3/P2-7 + 文档对齐 P2-5)→ 153 tests**
**S 2026-11-04 门禁真接线 — perf 预算门禁真断言 + CI workflow(fmt/clippy/test/perf)+ 仓库卫生 + RETURNING 回归修复 + GUI 手工烟测 → 173 tests**
**T 2026-11-13 盲区狩猎轮(plan `docs/plans/2026-11-13-blind-spot-hunt.md`)— T4a engine 6 项已知缺陷钉成能红的测试(R-021)+ T5 练习页判题抽纯函数 + 表驱动测试(R-019)→ 176 tests**
**U 2026-11-16 通读全项目轮(同一 plan 的 §7 新增 T12..T19)— T1 parity 门禁修到能红(R-017)+ T2 perf 门禁去假绿灯 + T6 CLI 集成测试(10 条)+ H2 rebuild 原子性(R-023)+ H3 错题本原子写(R-024)+ H4 app 状态硬化(R-025)+ 引擎卫生(R-027)+ UI 响应性(R-028)+ 文档漂移订正(R-026)+ 全仓 fmt + 平台培训文档清单入库 → 248 tests**
**U+ 2026-11-16 code review 整改轮(两轴:Standards / Spec)— 错误类型化(`RebuildError` → thiserror + `#[source]`;engine 新增 `EngineError::from_source`)+ 两份「原子写」实现合并到 `atomic_write.rs` + `SearchExecutor`/`DbStatusBanner` 搬进 `ui/common.rs` + perf 阈值按本机锚点重标定(21.0 ms)+ T4a 钉红的 6 条**全部转成常跑并通过**(ignored 6 → **0**)+ 文档失真订正 → 248 tests / 0 ignored**
**未完成(诚实清单)**:T7 卡片差分 / T9 检索召回差分 / T11 property 测试 —— 三个 agent 的会话被 API 配额耗尽(429)中断,未动工;另有 N1(`shell.rs` 在 `onclick` 里调 hook)、N2(「全部清空」无二次确认)两项未做。详见 plan 的 §8。

报表:`docs/reports/R-001..R-013` + `R-015` + **`R-016`(2026-11-04 全量代码审计,末尾附 GUI 手工烟测记录)** + `R-017`(parity 门禁自举)+ `R-019`(练习页判题抽纯函数)+ `R-021`(engine 侧 6 项已知缺陷钉成能红的测试)+ **`R-022`(perf 门禁去假绿灯 + 阈值按本机重标定)** + **`R-023`(rebuild 原子性)** + **`R-024`(错题本原子写)** + **`R-025`(app 状态硬化)** + **`R-026`(文档漂移订正)** + **`R-027`(引擎卫生)** + **`R-028`(UI 响应性)** + `R-COVERAGE.md` + `R-PERF.md` + `R-FINAL.md` + `2026-11-13-lot-map-research-and-code-audit.md`(盲区审计)+ **`docs/plans/2026-10-12-audit-fix.md`** + **`docs/plans/2026-10-12-watcher-integration.md`** + **`docs/plans/2026-11-13-blind-spot-hunt.md`**
编号缺口 `R-014` / `R-018` / `R-020` —— **从未存在过**(`git log --all --diff-filter=A -- 'docs/reports/R-014*'` 为空);按 `docs/agents/issue-tracker.md` 约定,报告 ID 三位递增、**不复用**
设计:`docs/architecture.md` + `docs/port-from-python.md` + `docs/engine-design.md`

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
crates/exam-engine/src/perf_budget.rs  — perf 预算阈值 + 门禁判定(Phase S;阈值从 Markdown 搬进代码)
crates/exam-engine/benches/perf.rs     — divan 6 gates + **真断言**(Phase S:此前零断言)
crates/exam-engine/examples/smoke_realdata.rs — 真实数据 smoke
crates/exam-app/src/state.rs           — AppState (db + signals)+ RebuildError 类型化错误 + watcher
crates/exam-app/src/atomic_write.rs    — 原子写(temp→fsync→rename);wrongbook 与 settings 共用
crates/exam-app/src/wrongbook.rs       — 错题本(原子写 + 损坏存证)
crates/exam-app/src/ui/common.rs        — SearchExecutor(防抖+后台执行)与 DbStatusBanner(页面间共用)
crates/exam-app/src/ui/settings.rs     — 数据根 + 主题 + DB 徽章
crates/exam-app/src/ui/ask.rs          — 查题页(搜索走 SearchExecutor)
crates/exam-app/src/ui/cards.rs        — 背题页(卡片检索)
crates/exam-app/src/ui/practice.rs     — 练习页(有序分批 + 判题 + 错题本入库)
crates/exam-app/src/ui/wrong.rs        — 错题本页
crates/exam-cli/src/main.rs            — CLI 9 个子命令
crates/exam-cli/tests/cli_integration.rs — CLI 集成测试 10 条(T6)
crates/exam-engine/src/error.rs        — EngineError + from_source(保住类型化 source)
scripts/parity_check.py                — parity 门禁(按 id 配对 + 比 meta + 变异自测)
scripts/dump_parity.sh                 — Python ↔ Rust dump 对拍
.github/workflows/ci.yml             — CI: engine(ubuntu) fmt/clippy/test + app(macos) clippy/test + perf gate(ubuntu)
rust-toolchain.toml                   — 锁 1.99.1(rustfmt 漂移会让 fmt 门禁在无关 PR 上变红)
docs/platform-training-docs.md        — 平台培训文档清单(人读);.json 同名(机器可读) ✅ 已入库(2026-11-16 抢救,T19)
```

## 2026-10-26 平台培训文档清单(新增资料源)

**数据源**:知学云 `kc.zhixueyun.com` 本人账号「我的学习」—— 223 门课程 / 187 个文档 / 合计约 1.05 GB(1,049,806,066 B)
**产物**:`docs/platform-training-docs.md`(按专业分组的清单)+ `docs/platform-training-docs.json`(机器可读)
**抓取**:`zhixueyun-kc-video` 技能新增 `scripts/kc_docs_collect.py`(`preview-new` → 公开 CDN `/document/<hash>.<ext>`,GET 免鉴权)
**口径**:专业分类是按文件名+课程名关键词打分,属本仓库整理口径,非平台官方分类
**未做**:不下载正文、不入库(清单只给地址);若要进 FTS 索引,下一步是把 pdf/docx 转文本后走既有 source 注册

> ⚠ **2026-11-05 补记**:这一节(以及产物 `docs/platform-training-docs.*`)是 2026-10-26 在**主 checkout 的工作区**里写的,
> **当时没提交** —— 所以本分支(以及 `main` 的已提交历史)里一直查不到。现已把记录并回本文件;
> 产物文件已随 T19 抢救入库(`docs/platform-training-docs.{md,json}`,2026-11-16)。

## 2026-10-12 Audit Round 摘要

3 reviewer 并行 (correctness / security / quality) → 12 fix steps 落地,见 `docs/plans/2026-10-12-audit-fix.md`。
**PR**:#1 **已合并**(`c06aca2`)。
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

> ⚠ **2026-11-04 修正**:上面 "diff:6 行 ≈ 0.00%" 的**判据是坏的** —— 分母用 `wc -l` 行数,而两个 dump 都是单行 JSON → 分母 0 → 差异率恒为 0.00%(假绿门禁)。P0-2 已把分母改成题目条数,同日重跑真实数据:**0/1768 不一致(0.00%)**,并加了门禁自测证明它能变红。详见 R-015。

## 2026-10-26 资料库改 SQLite 主库(Python 侧)

- 决策与实测:`~/x_videos-dowloads/exam-lookup/DATA_FORMAT.md`
- 主库:`exam-lookup/jr/out/docs.sqlite`(13.6 MB,schema v1,187 条清单 / 177 条有正文 / 2,772 chunk)
- 冷启动 531 ms → 6 ms,增量更新 整库重建 → 32 ms/篇,答题准确率同语料下不变(43/62)
- 快照导出口:`exam-lookup/jr/out/docs_export.json`(带 schema_version);`docs/platform-training-docs.*` 仍是人读/Rust 侧清单,本次未覆盖
- 本仓库无代码依赖该清单(`grep` 仅命中 docs 与 HANDOFF),无需改动

> ⚠ **2026-11-05 补记**:同样是在主 checkout 工作区写的、**当时没提交**,本分支与 `main` 的已提交历史里都没有。
> 现已并回本文件。内容本身是 **Python 侧仓库**(`~/x_videos-dowloads/exam-lookup`)的状态,不在本仓 Rust 代码里。

> ⚠ **2026-11-16 复测**:上面那行是 **2026-10-26 的快照**,Python 侧主库此后又长过 ——
> `jr/out/docs.sqlite` 现在 **16.9 MB / `user_version=2` / 192 条 documents(其中 182 条 `chars>0`)/ 2,844 chunk**。
> 该库仍在变动,数字以实测为准(复算:`sqlite3` 只读打开数 `documents` / `chunks` 行数)。

## 2026-11-04 审计修复轮(Phase R)

**来源**:代码审计报告 R-016 —— 已归档进仓 `docs/reports/R-016-code-audit-2026-11-04.md`(仓外副本 `~/develop_software/exam-lookup-rs-audit-2026-11-04.md`)。
**分支**:`worktree-audit-fix-2026-11-04`(worktree 隔离,未合 main)。
**结果**:129 → **153 tests**(engine 130 / app 23 / cli 0),clippy 0 error,fmt clean,真实数据 parity 0.00%。

| # | 修复 | 根因 → 修法 |
|---|---|---|
| P0-1 | 宽容反序列化 + per-file 隔离 | `answerText` 类型不同 → 整个 bank 反序列化失败 → `Option` 宽容解析 + 单文件失败不拖垮整 bank |
| P0-2 | parity 门禁分母修正 | 分母用 `wc -l` 行数(两个 dump 都是单行 JSON → 分母 0 → 恒 0.00% 假绿)→ 改题目级比较,分母 = 题目条数;新增门禁自测(能变红) |
| P1-1 | `q_fts` 扇出 + 跨 bank 同 id 丢题 | FTS 触发词多行 + `q.id` 主键跨 bank 撞 id → `q_fts` 去重 + id 加 bank 前缀 |
| P1-2 | LIKE 转义失效 | `LIKE` 未带 `ESCAPE` → `%`/`_` 语义被吃 → 补 `ESCAPE '\'` 并让测试真的验证 SQL(旧测试查的是常量,不是行为) |
| P1-3 | watcher 代际隔离 + 真正 join | 共享 stop flag → 新代 `store(true)` 复活旧代,旧代用**旧 data_root** 重建覆盖新索引 → 每代专属 flag + `stop_watcher` 真正 `join()`(旧代码只 `take()` 句柄 = detach) |
| P1-4 | 重建索引移出 UI 线程 | 同步重建 → 窗口冻结,且 `rebuilding.set(true)` 与 `set(false)` 之间无让出点 → "重建中…" 永远渲染不出来 → 重建搬到后台 OS 线程,结果经 `futures_channel::oneshot` 回 UI 线程再更新 signal |
| P2-3 | DB 迁移路径 | 无 `user_version` → schema 变更无迁移通道 → 加 `user_version` + 迁移脚本 |
| P2-7 | cache status 按读取时刻计算 | 存的 `status` 是**写时**值 → 读出来永远"新鲜" → 读取时按 age 重算(但保留写时的 `Expired` 失败标记) |
| P2-5 | 文档数字对齐 | README/HANDOFF/报表的测试数、bank 数、source 数、Dioxus 版本、Phase 序号全漂 → 全部对齐实测值 |

**踩坑**:
- `dioxus::spawn` **不存在** —— `spawn` 在 `dioxus::prelude`(`dioxus_core` 导出);且 Dioxus desktop 的 executor 就是主线程,光用 `dioxus::prelude::spawn` 照样卡 UI → 阻塞活儿必须走 `std::thread`。
- `Signal<T>` 默认 `UnsyncStorage`(非 `Send`/`Sync`)→ 跨线程回写 signal 会编译失败;用 oneshot 把结果送回 UI 线程再 `set`。
- cache status 重算一度把 scheduler 的**失败标记**一起洗掉(`tick` 失败时写 `status=Expired`)。判别依据:成功加载恒写 `Fresh`(`compute_status(now, ttl, now)` → age 0 < ttl;所有 `Interval` 的 ttl ≥ 1s),所以"存储值是 `Expired`" ⇔ "上次加载失败",保留不动。

## 2026-11-04 Phase S:门禁真接线(perf 门禁 / CI workflow / 仓库卫生 / GUI 烟测)

**来源**:R-016 审计的 P2 章。上一轮(Phase R)落了 10 项修复,但**门禁本身**仍是纸面上的 ——
`docs/reports/R-PERF.md` 里写的"Perf 预算超过即触发 CI failure"指向一个**根本不存在的 CI**。

**分支**:`worktree-audit-fix-2026-11-04`(**PR #2,OPEN**)
> **2026-11-16 补注**:这一轮的工作**已在集成分支 `blind-spot-hunt-2026-11-16` 里**
> (它以本分支为基线)。**不要再去合 PR #2** —— 合集成分支一个就够。
> 本节的数字是那一轮结束时的快照,现状见「当前状态」表。
**结果**:153 → **173 tests**(engine 150 / app 23 / cli 0),clippy 0 error,fmt clean,真实数据 parity 0.00%。

| 项 | 根因 → 修法 |
|---|---|
| RETURNING 回归 | `INSERT ... ON CONFLICT DO UPDATE ... RETURNING rowid` 让 upsert **慢 3 倍**(400 行 fixture:22.3 ms → 7.0 ms)→ 去掉 `RETURNING`,改 `SELECT rowid FROM q WHERE src = ? AND id = ?`(走 `sqlite_autoindex_q_1`) |
| P2-6 perf 门禁 | 6 个 bench **零断言**,阈值只活在 Markdown → 阈值搬进 `crates/exam-engine/src/perf_budget.rs`;门禁与 bench **共用同一组函数**(否则门禁量的不是 bench 声称的那条路径) |
| P2-10 仓库卫生 | `.omc/` 等本地产物没进 `.gitignore` → 补上 |
| CI workflow | 门禁全靠人手动跑 → `.github/workflows/ci.yml`:engine(ubuntu) fmt/clippy/test + app(macos) clippy/test + perf gate(ubuntu)。parity 门禁**故意不在 CI 里**(它要外部 Python 仓库 `~/x_videos-dowloads/exam-lookup`,runner 上没有) |
| GUI 手工烟测 | P1-3/P1-4 只有真机能验 → 240,000 题合成语料下实跑三条断言,记录进 R-016 末尾 |

**踩坑**:
- **divan 会吞 panic** —— divan 0.1.21 在 `thread_pool.rs::broadcast_task` 里 `catch_unwind` 掉 bench 函数的 panic,把 catch 到的 `Err` **直接 drop**,进程退出码**仍然是 0**。门禁**绝不能 panic**,必须用失败标志 + `std::process::exit(1)`。
- **统计量取 P25 不是 median** —— median 在忙机上批次间摆 ±40~60%,P25 只摆 ±3% → 阈值必须给批次间漂移留余量。
- **CI runner 比开发机慢** —— perf 门禁用 `EXAM_PERF_BUDGET_SCALE=3` 统一放宽 3 倍;非法值退回 1.0(缩放坏了不会让门禁失效)。
- **`rust-toolchain.toml` 锁 1.99.1** —— rustfmt 版本漂移会让 fmt 门禁在**无关 PR** 上变红,那比没有门禁更坏。

### GUI 手工烟测(唯一只有真机能验的一层)

P1-3 / P1-4 覆盖不到线程调度与渲染时序,必须人工过。语料要**放大** ——
真实语料只有 1,768 题、重建不到 1 秒,"重建中…"**根本来不及渲染**;
本轮用 **121 题库 / 240,000 题 / 120,000 卡片(141 MB)** 合成语料。

| 断言 | 结果 |
|---|---|
| 手动重建时按钮显示"重建中…" | ✅ 按钮文案变"重建中…"且置灰禁用,状态段同步显示 |
| 窗口不冻结 | ✅ 重建进行中切「Cards」页正常渲染 |
| watcher 启停不卡 UI | ✅ 见下 |

**watcher 启停的关键证据**:关开关那条路径 `stop_watcher()` → `join()` 消费线程;若消费线程正在重建,
`join()` 会**阻塞到重建结束**。所以必须**在重建进行中**去关,才验得出 UI 有没有被拖住:

| 时刻 | 事件 |
|---|---|
| 23:08:32.581 | watcher 消费线程启动 |
| 23:08:54 | `touch` 语料文件 → 触发重建(跑了 33 秒) |
| ~23:08:57 | 点关 watcher → **UI 立刻**重绘成"未启用 — 需手动点「重建索引」";同一帧设置页显示 **"DB 未加载"**(= 重建进行中的标记) |
| 23:09:27.162 | 重建完成 |
| 23:09:27.184 | 消费线程退出(`join()` 在重建结束后 22 ms 返回) |

**UI 响应比消费线程真正退出早了 30 秒** → `join()` 阻塞的是**后台线程**,UI 线程全程没被拖住。

**附带发现(未修)**:重建期间顶部 DB 徽章显示旧题数 —— `ui/shell.rs:12` 的 `db_status_snapshot()`
每次渲染取一次快照,而 `rebuild_index` 一开始就把 `db_status` 置为 `Unloaded`
→ 徽章与设置页数字短暂不一致(重建结束后收敛)。表现层问题,不影响索引正确性。

### ⚠️ CI workflow commit 推不上去(需人工一步)

CI workflow commit(`git log --oneline -1`,subject 是 `ci: 加 CI workflow …`)在本机 keychain 的
`hgxszhj-pixel` OAuth token 下**推不动**:

```
! [remote rejected] HEAD -> worktree-audit-fix-2026-11-04 (refusing to allow an OAuth App to
create or update workflow '.github/workflows/ci.yml' without 'workflow' scope)
```

token **缺 `workflow` scope**。GitHub 按**推的树内容**判定 → **调换 commit 顺序也躲不掉**:
只要**要推的那个 commit 的树里**含 `.github/workflows/*.yml`,整个 push 都被拒(不是只拒那一个文件)。
所以只有两条路:

- **排到最后推**:workflow commit 之前的所有 commit 都先推完(它们的树里没有 workflow),
  workflow commit 单独留着 —— 本轮就是这么排的;
- **或者先补 scope**:`gh auth refresh -h github.com -s workflow` 之后,
  workflow commit 排在哪儿都能推,不用再折腾顺序。

解根因需要**人工浏览器授权**:

```bash
gh auth refresh -h github.com -s workflow
git push
```

(SSH key 认证到的是**另一个** GitHub 账号 `hgxszhj`,对本仓库无写权限 —— 换 SSH 没用。
实测 `ssh -T git@github.com` → `Hi hgxszhj!`,`git push git@github.com:hgxszhj-pixel/...` →
`Permission to hgxszhj-pixel/exam-lookup-rs.git denied to hgxszhj`。)

**2026-11-16 现状**:本轮集成分支 `blind-spot-hunt-2026-11-16` **同样推不上去** ——
它继承自 `worktree-audit-fix-2026-11-04`,树里含 `.github/workflows/ci.yml`,
所以**整个 push 被拒**,不是只拒那一个文件。**先补 scope,再推**;补不了 scope 就只能本地留着。

## 主 checkout 未提交改动(2026-11-05 实测)

**位置**:`/Users/hgxszhj/develop_software/exam-lookup-rs`(分支 `main`,HEAD = `c06aca2` = PR #1 合并点)
**状态**:`git status --porcelain` → **28 个已改 + 3 个未跟踪**(2026-11-16 复核,**与 2026-11-05 实测一致,本轮没动过主 checkout**)

⚠️ **一句话:审计工作一件都不在这里。** 主 checkout 装的是**审计前**的代码;
本轮 9 项 P0/P1/P2 修复全部只在本分支上。主 checkout 的"脏"是**排版 + 依赖漂移 + 交接文档**。

### 28 个已改文件 = 三类,没有第四类

| 类 | 文件 | 是什么 | 证据 |
|---|---|---|---|
| rustfmt 重排 | 26 个 `.rs` | 有人/某次会话在主 checkout 跑了 `cargo fmt`,把 main HEAD 的旧排版改成当前 rustfmt 的排版(`use` 排序、struct literal 展开、签名换行) | **决定性证据**:把 main HEAD 干净检出到临时目录跑 `cargo fmt` 后,产物与主 checkout 工作区的 26 个 `.rs` 文件**逐字节完全相同(26/26)** —— 即工作区 ≡ `rustfmt(main HEAD)`,**零语义改动** |
| Cargo.lock 依赖漂移 | `Cargo.lock` | +21 行:新增 `askama_escape 0.13.0`、`dioxus-ssr 0.7.10`(dioxus 0.7.10 的 ssr feature 传递依赖);`Cargo.toml` 的版本声明没动 | `git diff main -- Cargo.lock` 只增两个 `[[package]]` 块 |
| 交接文档 | `HANDOFF.md` | +17 行 = 上面两节 2026-10-26 记录(已并回本文件,见两处 ⚠ 补记) | — |

**方向别搞反**:这份 rustfmt 改动**不是垃圾** —— 它把 main 从「fmt 不合规」修成「合规」:
main HEAD 干净检出跑 `cargo fmt --all -- --check` → **exit 1(73 处 diff)**;
主 checkout 工作区跑同一命令 → **exit 0**。而且排版风格与本分支一致
(例 `upsert_meta(&self.conn, "last_rebuild_at", &now_iso8601())?;` 单行,本分支同为单行)。
但它**合并时挡路**,且内容会被分支版本整体替换 → **合并前丢掉**(见处置顺序)。

### 审计工作不在主 checkout 的反证

| 文件 | 主 checkout 工作区 | main HEAD | 本分支 |
|---|---|---|---|
| `crates/exam-engine/src/index.rs` | 616 行 | 600 行 | **1564 行** |
| `crates/exam-app/src/state.rs` | generation / AtomicBool 痕迹 **4 处** | — | **11 处**(P1-3 watcher 隔离) |
| `crates/exam-app/src/settings.rs` | `futures_channel` / `oneshot` **0 处** | — | **2 处**(P1-4 后台线程重建) |
| `Cargo.lock` | **无** `futures-channel` | 同左 | **有** |

28 个文件里 **12 个与本分支完全一致** —— 因为审计轮压根没碰它们;
另外 16 个不同,差异**全部**落在上面三类里。

### 3 个未跟踪

| 路径 | 大小 | 处置 |
|---|---|---|
| `docs/platform-training-docs.md` | 49,863 B | ✅ **已救**(T19,2026-11-16 单独提交进集成分支);主 checkout 里这份副本还在,合并后可删 |
| `docs/platform-training-docs.json` | 121,267 B | 同上 |
| `.omc/` | 4 KB × 2 | 不用管 —— 本分支 `.gitignore` 第 14 行已忽略 `.omc/`,合并后自动消失 |

### 处置顺序(不能反)—— **2026-11-16 更新**

1. **先合集成分支** `blind-spot-hunt-2026-11-16` → `main`,再处理主 checkout。
   反过来必卡:main 这 28 个本地改动与合并进来的文件重叠,
   `git merge` 会直接拒绝(`Your local changes to the following files would be overwritten by merge`)。
   ⚠️ **它包含 `worktree-audit-fix-2026-11-04` 的全部工作**(PR #2 的内容)→
   合它一个就够,不必再单独合 PR #2。
   ⚠️ **合之前先补 token scope**:`gh auth refresh -h github.com -s workflow`,
   否则**推不上去**(树里含 `.github/workflows/ci.yml`)。
2. 合并前在主 checkout `git checkout -- .` —— 丢掉 fmt 重排 + Cargo.lock 漂移 + HANDOFF 旧版。
   分支版本**已经是** fmt 合规、且带着审计要的 `futures-channel`,这 28 个文件的内容会被整体替换。
   HANDOFF 的 2026-10-26 两节已在合并内容里,不会丢。
   (主 checkout 里 `docs/platform-training-docs.{md,json}` 两份副本已被 T19 抢救进分支,
   合并完可直接删掉这两份 untracked 副本。)

## 下次会话候选(按风险排好序,可直接进排期)

**先做(阻塞合并)**

1. **解 token 阻塞**:`gh auth refresh -h github.com -s workflow` —— 否则集成分支推不上去,
   CI 也永远跑不了(它从来没真跑过)。SSH 没用(见上)。
2. **合并本轮**:branch `blind-spot-hunt-2026-11-16` → `main`(它已含 PR #2 的全部工作)。
   合并前先在主 checkout `git checkout -- .` 丢掉那 28 个脏文件(不丢 merge 会被拒)。

**P1 —— 真缺陷 / 门禁漏洞**

3. ~~**perf 门禁改成机器无关**~~ —— ✅ **已做**(R-057,2026-11-25):引擎出了
   `RowidStrategy` 开关,bench 同一轮同机量「生产路径 vs `RETURNING` 对照」按**比值**
   判红;绝对阈值由**机器速度系数**兜住慢机器。反证脚本 `scripts/perf_gate_red_test.sh`。
4. ~~**~100 处历史 `EngineError::other(format!(...))`**~~ —— ✅ **已做**(R-053):
   **94 处**转成类型化错误(`EngineError::from_source`),4 处刻意保留并写明理由。
5. **T7 卡片语料差分 / T8 `answers_*.json` 合并差分 / T9 检索召回差分 / T11 property 测试**
   —— 四个 ticket 都没做(T7/T9/T11 是 agent 会话被 API 配额 429 中断,工作树干净;
   T8 的验收也没做)。T9 做完 R-009 才算有基线,当前仍是「已知偏差,无基线」。

**P2 —— 结构 / 决策**

6. **文件超 800 行**(`coding-style.md` 的上限,2026-11-21 `wc -l` 实测):`index.rs` 2121、
   `state.rs` 1371、`scheduler.rs` 1013、`ui/practice.rs` 969;另有 **14 个生产函数**超 50 行
   (`index.rs` 5 个:最大 `insert_load_result` 131 行;`scheduler.rs` 2 个:`tick` 147 行;
   `state.rs` 4 个;`ui/practice.rs` 3 个:最大 `PracticePage` 177 行)。
   拆分要同步改 `docs/architecture.md` 的模块边界表 —— **别顺手拆**。
7. **`state.rs` 职责发散**:Theme / settings / 路径默认值 / DbStatus / watcher / 错误类型 / IO 都在里面。
   候选拆法:`settings.rs` / `watcher.rs` / `errors.rs`。
8. **R-004 决策未落地**:`crates/exam-app/Cargo.toml` 是 caret `0.7.9`,`Cargo.lock` 实解 **0.7.10**。
   要锁 `=0.7.9` 还是接受 `=0.7.10`,属依赖契约变更。
9. **`ui/shell.rs` 在 `onclick` 闭包里调 `use_navigator()`**(hook 应在渲染期调,
   本仓约定见 `router.rs:68`)。**未能构造出可复现的失败**,所以没动 —— 要动请先证伪。
10. **「全部清空」无二次确认**(`ui/wrong.rs`),且 `WrongBookStore::clear` 返回 `()`,
    写盘失败回传不了。
11. **`recovered_from_corrupt()` 没接进 UI** —— 错题本损坏目前**只有日志**,用户看不到提示条。
12. **`AppState::conn()` 把裸 `MutexGuard` 交出去**,调用方全程持 DB 锁(会挡住 watcher 重建)。

**已知但不影响正确性**

13. 重建期间顶部 DB 徽章显示旧题数(`ui/shell.rs` 每次渲染取快照 vs `rebuild_index` 先置 `Unloaded`)。
14. parity 门禁需外部 Python 仓库,进不了 CI(只能本地跑 / `workflow_dispatch`)。

## 验收命令

```bash
cargo build --workspace --locked
cargo test --workspace --locked                          # 309 passed (engine 205 / app 91 + cli 13;0 ignored)
cargo clippy --workspace --all-targets --locked -- -D warnings    # 0 error
cargo fmt --all -- --check                               # clean
cargo run --package exam-engine --example smoke_realdata
# perf 预算门禁(缩放只许收紧:EXAM_PERF_BUDGET_SCALE 被夹到 ≤1.0)
EXAM_PERF_BUDGET_SCALE=1 cargo bench --locked -p exam-engine --bench perf -- --sample-size 10
# 反证门禁能红(2026-11-25 起是**比值**判据,不再看绝对阈值):
bash scripts/perf_gate_red_test.sh
#   → 把生产路径注入 `RETURNING` 变体 → 比值 1.02 > 0.85 → 退出码 1;自动还原(见 R-057)
# CLI smoke
cargo run --bin exam-cli -- load --source json_banks --data-root /tmp/nonexistent_xxx
cargo run --bin exam-cli -- load --source json_banks --data-root /tmp/.
```