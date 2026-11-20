# R-041 — 文档漂移订正(第二轮)

**Ticket**:T21(计划 `docs/plans/2026-11-20-full-project-audit.md` §T21「文档漂移」)
**基线**:`audit-2026-11-20` @ `68a2156`
**分支**:`ticket/T21-doc-drift-2`
**来源**:文档卫生审计笔记 `docs-hygiene.md`(D-01..D-28)
**日期**:2026-11-20
**工具链**:`rustc 1.99.1` / `cargo 1.99.1`(与 `rust-toolchain.toml` 一致)

## 0. 范围与原则

**只改文档,不改代码行为、不改依赖契约。** 每条 finding 都先**重新对代码核验**一遍再动手 ——
审计笔记是起点,不是结论。凡是笔记说错、或代码已经变了而笔记没跟上的,一律在 §3 里点名。

**不在本 ticket 范围**(别的 agent 拥有 / 明令排除):

- `CLAUDE.md`(D-01..D-06)—— 另一个 agent 拥有,**未碰**。
- `docs/plans/2026-11-20-full-project-audit.md` —— 整合方更新状态,**未碰**。
- `docs/reports/R-030..R-040`(别的 agent 的报告文件)—— **未碰**。
- D-28(R-024 / R-025 的 app 测试基数互斥)—— 不够 confident,**两份报告都没改**,只在 §3 记录。

---

## 1. 已修的 finding(逐条:doc 原文 → 改后 → 代码证据)

### D-07 — perf 阈值 35 ms → 21 ms

**文件**:`docs/architecture.md`、`README.md`

| | 内容 |
|---|---|
| doc 原文 | `docs/architecture.md:62` \| `\| \`build_index\` (200 + 200) \| 22 ms \| 35 ms \|`<br>`README.md:167` \| `\| R-PERF \| Phase I 性能基线 + 容忍上限 \| ✅ build_index ≤ 35ms / search ≤ 2.5ms \|` |
| 改后 | `\| \`build_index\` (200 + 200) \| 16.845 ms \| 21 ms \|`(上限列 21 ms)<br>`\| R-PERF \| … \| ✅ build_index ≤ 21ms / search_fts ≤ 2.5ms / search_like ≤ 3.0ms \|` |
| 证据 | `crates/exam-engine/src/perf_budget.rs:320-322` → `pub const BUILD_INDEX: PerfBudget = PerfBudget { name: "build_index", limit_ms: 21.0, … }`;<br>`perf_budget.rs:296` → `pub const BUILD_INDEX_FIXED_MS: f64 = 16.845;`(基线)<br>`perf_budget.rs:300` 注释「2026-11-16 重新标定:28 ms → 21 ms」;<br>`docs/reports/R-PERF.md:63` 已经是 `≤ 21 ms`(旧文档是唯一落后者) |

**顺带修的**:`docs/architecture.md` 性能表里 `search_like` 的「基线 1.8 ms / 多 CJK OR」也是错的 ——
`R-PERF.md:51-55` 明确写「旧版本文把 `search_like` 描述成『多 CJK 短语 OR-join』—— 那**正是 bug**」,
实测基线是 ~0.90 ms。改成 `~0.90 ms` / `(LIKE 兜底路径)`。`search_fts` 基线同步改成 `~1.13 ms`
(`R-PERF.md:64`)。两个**上限**(2.5 / 3.0 ms)本来就对,没动。

---

### D-08 — 「fetch 失败 → `CacheStatus::Stale`,不重试」

**文件**:`docs/architecture.md`

| | 内容 |
|---|---|
| doc 原文 | `3. 所有 fetch 失败 → \`CacheStatus::Stale\` + \`R-007\`,不重试` |
| 改后 | `3. 所有 load 失败 → \`CacheStatus::Expired\` + \`R-007\`;**会重试**,按 source 指数退避(5s → 10s → … → 300s 封顶)` |
| 证据 | `crates/exam-engine/src/cache.rs:186-187`「失败时写 `Expired`」;`cache.rs:213` 读路径 `CacheStatus::Expired => CacheStatus::Expired` 保留该标记;<br>`crates/exam-engine/src/scheduler.rs:27` `const BASE_BACKOFF_SECS: i64 = 5;`;`:31-33` `next_backoff_secs(attempts)` → 5,10,20,40,80,160,300;`:344-346` `e.attempts += 1; e.next_retry_at = now + next_backoff_secs(...)` |

注:同一条不变式在 `README.md:157`(R-007 行)本来就写的是「写 cache notes + 指数退避」,两处原本自相矛盾。

---

### D-09 — `LoadResult.answers` 不存在 + `answers_*.json` 实际被跳过

**文件**:`docs/port-from-python.md`、`docs/architecture.md`

| | 内容 |
|---|---|
| doc 原文 | `\| \`ingest_answers.py\` \| \`source/json_banks.rs::LoadResult.answers\` \| \`answers_*.json\` 与 banks 合并加载 \|` |
| 改后 | `\| \`ingest_answers.py\` \| 不移植(Rust 侧**不加载** \`answers_*.json\`) \| 上游 Python 已把答案合并进 \`banks/*.json\` 的 \`answerKeys\`,Rust 直接消费合并后的 banks;\`answers_*.json\` schema 不同(顶层是 \`{<bank>: []}\`),\`json_banks.rs\` 明确跳过 \|` |
| 证据 | `crates/exam-engine/src/source/mod.rs:74-79` → `pub struct LoadResult { bank_id, meta, questions, cards }`(**无 `answers` 字段**);<br>`crates/exam-engine/src/source/json_banks.rs:99` `pub const ANSWER_PREFIX: &'static str = "answers_";`;`:157-160` 跳过答案文件 / selftest / 备份;`:22` 模块注释「答案文件 schema 不同(顶层是 \`{<bank>: []}\`)」;`:378-383` 用例 `load_skips_answer_files` 断言不返回 `answers_` 开头的 bank |

**顺带修的**:`docs/architecture.md` 数据流图原来把 `answers_*.json` 画成 `Source::load(path)` 的输入,
已改成 `│   answers_*.json  ← 跳过(schema 不同)  │`。

---

### D-10 — `tokio` / `run_loop` / `tokio::spawn`

**文件**:`docs/engine-design.md`

| | 内容 |
|---|---|
| doc 原文 | `:15` \| `调度循环 (\`runOnce\` / \`loop\`) \| \`scheduler.rs::run_loop\` async \| \`tokio\` \|`<br>`:76` `4. **Scheduler 单源独立 panic**:\`tokio::spawn\` + \`JoinHandle\` 隔离,一源挂不影响他源` |
| 改后 | `:15` \| `调度循环 (\`runOnce\` / \`loop\`) \| \`scheduler.rs::run_loop_for\`(阻塞 std 线程循环) \| std \|`<br>`:79-80` `3. **CacheStatus::Expired 才触发重跑**…` / `4. **Scheduler 单源失败隔离**:逐 source 记一条 issue 后继续跑其它 source;失败的 source 按指数退避(5s → 10s → … → 300s 封顶)后再试` |
| 证据 | 全仓零 tokio:`grep -rn tokio Cargo.toml crates/*/Cargo.toml` → **0 命中**;`grep -rn 'tokio::test' crates --include='*.rs'` → **0 命中**;<br>`crates/exam-engine/src/scheduler.rs:372` `pub fn run_loop_for(&mut self, data_root: &Path, duration: Duration, stop: Arc<AtomicBool>) -> Vec<TickOutcome>`;`:388` `std::thread::sleep(self.config.tick_resolution);`;`:7` 模块注释「**运行循环**: \`run_loop_for(duration, stop)\` 在 std 线程内阻塞 tick」;<br>单源隔离:`scheduler.rs` 逐 source 记 issue 后 continue(用例 `source_level_failure_is_recorded_and_other_sources_continue`) |

---

### D-11 — README 报表索引漏 10 份 + 「无 R-014」与 HANDOFF 矛盾

**文件**:`README.md`

| | 内容 |
|---|---|
| doc 原文 | `:147` `> 报表 ID **无 R-014**(编号空缺,与 Phase B 同理)。`<br>索引表止于 `R-016`,随后直接跳 `R-COVERAGE` / `R-PERF` / `R-FINAL` |
| 改后 | `:147` `> 报表 ID **无 R-014 / R-018 / R-020** —— 三个编号**从未存在过**(不复用,见 \`docs/agents/issue-tracker.md\`)。`<br>索引表补齐 R-017 / R-019 / R-021 / R-022 / R-023 / R-024 / R-025 / R-026 / R-027 / R-028 十行,末尾加一行说明「2026-11-20 通读全项目轮的新报表(`R-030` 起)见 `docs/reports/` 目录,未并入本表」 |
| 证据 | `ls docs/reports/` → R-017 / R-019 / R-021 / R-022 / R-023 / R-024 / R-025 / R-026 / R-027 / R-028 全部存在;<br>`HANDOFF.md:44`「编号缺口 `R-014` / **`R-018`** / **`R-020`** —— **从未存在过**」;<br>`git log --all --diff-filter=A -- 'docs/reports/R-014*'` 为空 |

---

### D-12 — R-021「已修复 0 项 / 6 条 pinned red / `--ignored` 能跑红」全部过期

**文件**:`docs/reports/R-021-engine-known-defects-pinned.md`

| | 内容 |
|---|---|
| doc 原文 | `:23` `**已修复:0 项。已钉住(pinned red):6 项。**`<br>§5「复现命令」第 1 条 `cargo test --locked -p exam-engine --lib -- --ignored --test-threads=1` |
| 改后 | **加一段取代说明**(不改写历史):报告头 metadata 之后加 ⚠ 块,说明「本报告已被 `R-027` 取代(2026-11-16)」、`#[ignore]` 全仓 0 个、6 条全转常跑并通过、其中 2 条**真修**、item 5 用例改名、`-- --ignored` 现在跑不出东西;<br>`:23` 那行结论下面加一行「⚠ 这条结论已被 R-027 取代」 |
| 证据 | `grep -rn '#\[ignore' crates --include='*.rs'` → **0 命中**;<br>6 条用例**仍存在**且已转常跑:`cache.rs:667` `should_refresh_honours_interval_tier_not_only_stored_ttl` / `cache.rs:708` `negative_ttl_row_does_not_become_u64_max_refresh_interval` / `scheduler.rs:885` `poisoned_cache_mutex_must_not_panic_the_scheduler` / `scheduler.rs:933` `cache_read_error_is_surfaced_instead_of_being_swallowed` / `search.rs:908` `like_fallback_score_never_outranks_fts_relevance_score`;<br>**真修的 2 条**:`crates/exam-engine/src/search.rs:69` `const LIKE_FALLBACK_SCORE: f64 = -1000.0;`(兜底 score 哨兵)+ `crates/exam-engine/src/error.rs:85` `pub fn from_source<E>(…) -> Self`(保住类型化 source);<br>改名:`crates/exam-engine/src/error.rs:131` `engine_error_from_source_keeps_typed_source_so_downcast_can_recover_it`(原 `…_other_keeps_…`);<br>计划 `docs/plans/2026-11-13-blind-spot-hunt.md:450`「**6 条全部转为常跑并通过**(ignored 6 → **0**)。其中 2 条(LIKE 兜底 score 排序、`EngineError` 拍平)在本轮**真的修掉了**…详见 R-027」 |

---

### D-13 — exam-engine「89 tests」

**文件**:`docs/architecture.md`

| | 内容 |
|---|---|
| doc 原文 | `:16` `│ exam-engine (lib, 89 tests) …`<br>`:35` `\| \`exam-engine\` \| … \| ✅ 89 tests \|` |
| 改后 | `│ exam-engine (lib, 191 tests) …`<br>`\| \`exam-engine\` \| … \| ✅ 191 tests \|` |
| 证据 | **实跑**`cargo test --workspace --locked` → `Running unittests src/lib.rs (…exam_engine…)` / `test result: ok. 191 passed; 0 failed; 0 ignored; …`;<br>静态计数 `grep -rc '#\[test\]' crates/exam-engine/src` 逐文件合计 = 192,其中 `search.rs:1000` 那 1 处是**注释里的示例文本**,不是真用例 → 真实 191 |

---

### D-14 — R-024 里的 3 条测试名在代码里不存在

**文件**:`docs/reports/R-024-wrongbook-durability.md`

| | 内容 |
|---|---|
| doc 原文 | `:249` `\| \`write_atomic_replaces_target_instead_of_truncating_in_place\` \| … \|`<br>`:251` `\| \`write_atomic_leaves_no_temp_file_behind\` \| … \|`<br>`:252` `\| \`write_atomic_creates_missing_parent_directories\` \| … \|` |
| 改后 | `\| \`replaces_target_instead_of_truncating_in_place\`(\`crates/exam-app/src/atomic_write.rs:113\`) \| … \|`<br>`\| \`leaves_no_temp_file_behind\`(\`crates/exam-app/src/atomic_write.rs:98\`) \| … \|`<br>`\| \`creates_missing_parent_directories\`(\`crates/exam-app/src/atomic_write.rs:90\`) \| … \|`<br>另:`:222` 的「失败用例」表那行同样改名并注明「合并前叫 \`write_atomic_…\`」;<br>§5.1 的 RED 输出粘贴是**合并前的原始捕获**,上方加一段 ⚠ 说明「用例名已改名 / 实现已合并到 `atomic_write.rs`」,粘贴内容原样保留(那是历史日志,不该改写) |
| 证据 | `grep -rn 'fn write_atomic_replaces_target_instead_of_truncating_in_place' crates` → **0 命中**(其余两条同理);<br>`crates/exam-app/src/atomic_write.rs:90` `fn creates_missing_parent_directories()` / `:98` `fn leaves_no_temp_file_behind()` / `:113` `fn replaces_target_instead_of_truncating_in_place()`;<br>R-024 表格里另外 8 条用例名(`export_to_replaces_existing_target_atomically` 等)实测**仍在** `crates/exam-app/src/wrongbook.rs`,没动 |

---

### D-15 — R-026 的「验证命令」复现不出所引输出

**文件**:`docs/reports/R-026-doc-drift-correction.md`

| | 内容 |
|---|---|
| doc 原文 | `:70-71` `$ head -5 docs/platform-training-docs.md \| grep 文档` → `- 账号:本人(我的学习)——课程 223 门、文档 187 个` |
| 改后 | `$ head -6 docs/platform-training-docs.md \| grep 文档` → 两行输出(`# 知学云培训文档清单（按专业分组）` + `- 账号：本人（我的学习）——课程 223 门、文档 187 个`),并注明「账号行在**第 6 行**,`head -5` 只到标题行」 |
| 证据 | 实跑 `head -5 docs/platform-training-docs.md \| grep 文档` → `# 知学云培训文档清单（按专业分组）`(账号行**不在**前 5 行);<br>实跑 `head -6 …` → 才出账号行,且**全角**标点(`账号：本人（我的学习）`),原文抄的是半角 |

**笔记里说的另一条已经好了**:`:60-62` 的 python 命令在本基线上**已是**修好的版本
(`print('docs', len(d['docs']), 'courses', d['courses'])` —— 没有 `len(d['courses'])`),
`python3` 实跑输出 `docs 187 courses 223` / `bytes 1049806066` 与文档一致。这半条**无需改动**。

---

### D-16 — `Interval::Realtime(Duration)` 带了不存在的 payload

**文件**:`docs/engine-design.md`

| | 内容 |
|---|---|
| doc 原文 | `\| \`Time.Test/Realtime/Fast/Default/Common/Slow\` \| \`enum Interval { Test, Realtime(Duration), Fast, Default, Common, Slow }\` \| std \|` |
| 改后 | `\| … \| \`enum Interval { Test, Realtime, Fast, Default, Common, Slow }\`(档位秒数在 \`impl Interval::as_secs\`) \| std \|` |
| 证据 | `crates/exam-engine/src/source/mod.rs:29-36` → `pub enum Interval { Test, Realtime, Fast, Default, Common, Slow }`(6 个变体**都无 payload**);`:39-48` `pub const fn as_secs(self) -> u64` → Test=1 / Realtime=120 / Fast=300 / Default=600 / Common=1800 / Slow=3600 |

---

### D-17 — `pub trait Source: Sync` 的签名全错

**文件**:`docs/engine-design.md`

| | 内容 |
|---|---|
| doc 原文 | `:35-38`<br>`pub trait Source: Sync {`<br>`    fn load(&self, data_root: &Path) -> Result<Vec<LoadResult>>;`<br>`}` |
| 改后 | `pub trait Source: Sync + Send + 'static {`<br>`    fn id(&self) -> &'static str;`<br>`    fn display_name(&self) -> &'static str;`<br>`    fn interval(&self) -> Interval;`<br>`    fn load(&self, data_root: &Path) -> Result<LoadOutcome, EngineError>;`<br>`}` |
| 证据 | `crates/exam-engine/src/source/mod.rs:107-118` —— 逐字一致;<br>`source/mod.rs:8` 不变量注释「每个 source 必须 \`Send + Sync + 'static\`」;<br>另:`source/mod.rs:74-79` `LoadResult` / `:97-105` `LoadOutcome { results, issues }` |

**顺带修的**:同文件「增量扩展示例」的 `impl Source for DocIndexSource` 代码块也是旧签名
(缺 `display_name`、返回 `Vec<LoadResult>`、还造了一个不存在的 `docs` 字段),
已改成与真 trait 一致的写法(`LoadOutcome { results: vec![LoadResult { questions: vec![], cards: vec![...] }], issues: vec![] }`)。

---

### D-18 — 引用了不存在的 `fetch.rs`

**文件**:`docs/engine-design.md`

| | 内容 |
|---|---|
| doc 原文 | `\`Source::load\` 是**同步**的 — 因为 \`exam-engine\` 不发网络,只读本地 JSON,无 IO 阻塞。\`fetch.rs\` 留给后续远程源(R-007 暂不启用)。` |
| 改后 | `\`Source::load\` 是**同步**的 — 因为 \`exam-engine\` 不发网络,只读本地 JSON,无 IO 阻塞。`<br>仓库里**没有** \`fetch.rs\`,也没有远程 source —— 网络 IO 的失败处理只落在 cache / scheduler 层(R-007)。` |
| 证据 | `ls crates/exam-engine/src/` → `cache.rs error.rs index.rs lib.rs parse.rs perf_budget.rs scheduler.rs search.rs source/ types.rs watcher.rs` —— **无 `fetch.rs`**;`grep -rn 'fetch.rs' crates --include='*.rs'` → 0 命中 |

---

### D-19 — 路由写 `/learn`(不存在)+ CLI 只列 3/8 个子命令

**文件**:`docs/architecture.md`

| | 内容 |
|---|---|
| doc 原文 | `:26-28`<br>`│   sources / load / tick        │  /learn /practice /cards │` |
| 改后 | `:25-29`(盒宽重排成 2 格对齐)<br>`│   sources/load/index/search/ │  /ask /practice /cards     │`<br>`│   dump/cache/tick/run        │  /wrong /settings          │` |
| 证据 | `crates/exam-app/src/router.rs:9-31` → `Route` 枚举只有 `/`(Index)、`/ask`(AskPage)、`/practice`(PracticePage)、`/cards`(CardsPage)、`/wrong`(WrongBookPage)、`/settings`(SettingsPage)、`/:..segments`(NotFound)—— **没有 `/learn`**;<br>`crates/exam-cli/src/main.rs:30-95` → `enum Cmd { Sources, Load, Index, Search, Dump, Cache, Tick, Run }` = **8 个子命令** |

---

### D-20 — 阶段标记停在 Phase A / Phase J

**文件**:`docs/architecture.md`

| | 内容 |
|---|---|
| doc 原文 | `:36` `\| \`exam-cli\` \| exam-engine / clap \| CLI 入口 \| ✅ Phase A \|`<br>`:37` `\| \`exam-app\` \| exam-engine / dioxus 0.7.9 \| Dioxus desktop \| ✅ Phase J \|` |
| 改后 | `\| \`exam-cli\` \| exam-engine / clap \| CLI 入口 \| ✅ 8 个子命令 + 13 条集成测试 \|`<br>`\| \`exam-app\` \| exam-engine / dioxus 0.7.9 \| Dioxus desktop \| ✅ 6 个路由页 + 64 条测试 \|` |
| 证据 | `crates/exam-cli/src/main.rs:30-95`(8 个子命令)+ `crates/exam-cli/tests/cli_integration.rs`(13 条 `#[test]`,实跑 13 passed);<br>`crates/exam-app/src/router.rs`(6 个路由页)+ `crates/exam-app/src/**` 实跑 64 passed;<br>阶段进度见 `README.md:118-144` 的阶段表(已到 2026-11-20 通读全项目轮)与 `HANDOFF.md:36-40`(Phase U+) |

---

### D-21 — 「9 项修复」但阶段表只列了 8 项

**文件**:`README.md`

| | 内容 |
|---|---|
| doc 原文 | `:5` `> **状态**:Phase Q 完成 + **2026-11-04 审计修复轮**(9 项 P0/P1/P2 修复已落地)+`<br>`:141` `\| **2026-11-04 审计修复轮** \| P0-1 … / P2-3 DB 迁移路径 / P2-7 cache status 读取时计算 \| … \|`(只列 8 项) |
| 改后 | `:141` 的列表补上 `P2-5 文档对齐`(→ 9 项) |
| 证据 | `HANDOFF.md:36`「**R 2026-11-04 审计修复轮 — 9 项 P0/P1/P2 修复落地(P0-1/P0-2/P1-1/P1-2/P1-3/P1-4/P2-3/P2-7 + 文档对齐 P2-5)→ 153 tests**」 |

---

### D-22 — 验收命令缺 `--locked`

**文件**:`README.md`、`HANDOFF.md`

| | 内容 |
|---|---|
| doc 原文 | `README.md:62-65` `cargo build --workspace` / `cargo test  --workspace` / `cargo clippy --workspace --all-targets -- -D warnings` / `cargo fmt --all -- --check`<br>`HANDOFF.md:409` `cargo test --workspace   # 248 passed (…)` |
| 改后 | `README.md`:`cargo test --workspace --locked`、`cargo clippy --workspace --all-targets --locked -- -D warnings`,并加注释「与 CI 门禁一致,全程 --locked」;`cargo fmt` **保持不带** `--locked`(见 D-24)<br>`HANDOFF.md`:验收命令块 4 条按同样口径改(`build --locked` / `test --locked` / `clippy --locked` / `fmt` 不带);「当前状态」表的 Lint / Build 两行也补上 `--locked` |
| 证据 | `.github/workflows/ci.yml:47` `cargo clippy --locked …` / `:50` `cargo test --locked …` / `:68` `:71` / `:107` `cargo bench --locked …` —— CI 全程 locked;<br>`docs/agents/issue-tracker.md:26`「代码变更已合入集成分支,且 \`cargo test --locked --workspace\` 全绿」是 ticket 关闭的**硬条件**;<br>仓库有 committed `Cargo.lock`(148 KB),不带 `--locked` 时 Cargo 有权改写锁文件 |

---

### D-23 — HANDOFF 的 `index.rs` 1830 行

**文件**:`HANDOFF.md`

| | 内容 |
|---|---|
| doc 原文 | `:386-387` `6. **文件超 800 行**(\`coding-style.md\` 的上限):\`index.rs\` 1830、\`state.rs\` ~1400、`<br>`   \`scheduler.rs\` 960、\`ui/practice.rs\` 829;另有 3 个函数超 50 行。` |
| 改后 | `6. **文件超 800 行**(\`coding-style.md\` 的上限,2026-11-20 \`wc -l\` 实测):\`index.rs\` 1892、`<br>`   \`state.rs\` 1371、\`scheduler.rs\` 1022、\`ui/practice.rs\` 969;另有 3 个函数超 50 行。` |
| 证据 | `wc -l` 实测:`1892 crates/exam-engine/src/index.rs` / `1371 crates/exam-app/src/state.rs` / `1022 crates/exam-engine/src/scheduler.rs` / `969 crates/exam-app/src/ui/practice.rs` |

注:笔记只点了 `index.rs` 偏 62 行;实测**另外三个也偏了**(scheduler +62、practice +140、state −29),一并更正。

---

### D-24 — `cargo fmt --locked`(cargo-fmt 没有这个参数)

**文件**:`docs/plans/2026-11-13-blind-spot-hunt.md`

| | 内容 |
|---|---|
| doc 原文 | `:140` `在此之前能做的:把 \`ci.yml\` 里 **\`--locked\` 用在 \`fmt\` 上**(现在 fmt 不用 \`--locked\`,与其它步骤不一致)、补一个 …` |
| 改后 | 删掉那句建议,改成「在此之前能做的:补一个 \`workflow_dispatch\` 手动跑 parity 的入口说明、把 perf job 的 scale 语义写进 job summary。」+ 一段 ⚠ 说明「**不要给 \`fmt\` 加 \`--locked\`**:cargo fmt 没有这个参数,照做会变成 \`cargo fmt --locked --all -- --check\`,rustfmt 收到未知参数 → **fmt 门禁直接报错变红**」 |
| 证据 | `cargo fmt --help` 的 Options 只有 `-q/--quiet`、`-v/--verbose`、`--version`、`-p/--package`、`--manifest-path`、`--message-format`、`--all`、`--check`、`-h/--help` —— **无 `--locked`**;<br>`cargo fmt` 不是构建命令、不做依赖解析,`--locked` 对它无意义 |

**⚠ 与交办单的出入(见 §3.1)**:交办单说这条在 `docs/plans/2026-10-12-audit-fix.md`,
实测**那个文件里根本没有 `cargo fmt`,也没有 `--locked`**(`grep -n 'fmt\|locked' docs/plans/2026-10-12-audit-fix.md` → 0 命中);
`docs/plans/2026-10-12-watcher-integration.md` 同样 0 命中。全仓唯一出现「给 fmt 加 `--locked`」的地方
就是 `docs/plans/2026-11-13-blind-spot-hunt.md:140` —— **改在了真问题上**。

---

### D-26 — HANDOFF 的分支 / commit 指针过期

**文件**:`HANDOFF.md`

| | 内容 |
|---|---|
| doc 原文 | `:6` `**当前工作分支**:\`blind-spot-hunt-2026-11-16\` @ \`05dcf3e\`(本地,**推不上去** —— 见「CI workflow 推不上去」)` |
| 改后 | `**当前工作分支**:\`audit-2026-11-20\` @ \`68a2156\`(2026-11-20 通读全项目轮的整合分支;本地,**推不上去** —— 见「CI workflow 推不上去」)` |
| 证据 | `git worktree list` / `git branch` → 当前整合分支是 `audit-2026-11-20`;`05dcf3e` 已是三个 commit 之前的祖先 |

---

### 附:测试总数(README / HANDOFF / architecture.md)

| | 内容 |
|---|---|
| doc 原文 | `README.md:7` `**248 个 \`#[test]\`**(engine 178 / app 60 / cli 10;实跑 **248 passed + 0 \`#[ignore]\`**)`<br>`README.md:115` `当前总数见文首状态行(248 个 \`#[test]\`)`<br>`HANDOFF.md:16` `**248 passed** (engine 178 + app 60 + cli 10 …)` |
| 改后 | 全部改成 **268**(engine **191** / app **64** / cli **13**);`README.md` 阶段表新增一行「**2026-11-20 通读全项目轮**」;`HANDOFF.md:16` 的历史串补 `→ **268 通读全项目轮 +20(2026-11-20)**` |
| 证据 | **实跑**`/usr/local/bin/cargo test --workspace --locked`(exit 0):<br>`Running unittests src/main.rs (…exam_app…)` → `ok. 64 passed; 0 failed; 0 ignored`<br>`Running unittests src/main.rs (…exam_cli…)` → `ok. 0 passed`(bin 无单测)<br>`Running tests/cli_integration.rs` → `ok. 13 passed; 0 failed; 0 ignored`<br>`Running unittests src/lib.rs (…exam_engine…)` → `ok. 191 passed; 0 failed; 0 ignored`<br>合计 **268**,`#[ignore]` **0 个** |

阶段表里 `89/89 tests` 之类**没有改** —— `README.md:114` 自己写明「状态列的测试数 = **该阶段结束时的快照**」,
那些是 G/H/I… 各阶段的历史快照,不是当前值。

---

## 2. 改动的文件清单

| 文件 | 改动 |
|---|---|
| `docs/architecture.md` | D-07 / D-08 / D-09 / D-13 / D-19 / D-20(+ 顺带:`answers_*.json` 数据流、`source/*` 模块边界、`search_like` 基线) |
| `docs/engine-design.md` | D-10 / D-16 / D-17 / D-18(+ 顺带:增量扩展示例的 trait 签名) |
| `docs/port-from-python.md` | D-09 |
| `README.md` | D-07 / D-11 / D-21 / D-22 + 测试总数 248→268 + 新增一行阶段 |
| `HANDOFF.md` | D-22 / D-23 / D-26 + 测试总数 248→268 |
| `docs/reports/R-021-engine-known-defects-pinned.md` | D-12(加取代说明,不改写历史结论) |
| `docs/reports/R-024-wrongbook-durability.md` | D-14 |
| `docs/reports/R-026-doc-drift-correction.md` | D-15 |
| `docs/plans/2026-11-13-blind-spot-hunt.md` | D-24 |
| `docs/reports/R-041-doc-drift-round2.md` | 本文件(新建) |

**代码 / 脚本 / workflow 一行未改。**

---

## 3. 刻意**没有**改的,以及原因

### 3.1 D-24 的落点与交办单不符(已按真问题修)

交办单说 `docs/plans/2026-10-12-audit-fix.md` 里有 `cargo fmt --locked` —— 实测**没有**。
真问题在 `docs/plans/2026-11-13-blind-spot-hunt.md:140`(一个 ⛔ 阻塞中的 ticket 建议),
已按「doc 必须符合 code」的原则改成**撤回该建议 + 写明原因**。

### 3.2 D-25 `.github/workflows/ci.yml` perf job —— **未改**,但结论要更新

审计笔记 D-25 说「这道 job 大概率在共享 runner 上误红 / 从没真跑过」。
本轮实测:**perf 门禁本身是会红的**,笔记里「永远绿」的疑虑**已被 R-022 修掉**:

- `crates/exam-engine/benches/perf.rs:283-318` `fn gate(budget, m)`:超限 → `check(&effective, m.p25)` 返回 `Err` → `GATE_FAILED.store(true)`(`:316`);
- `crates/exam-engine/benches/perf.rs:550-563` `fn main()`:`catch_unwind(divan::main)` 兜 panic,`if panicked || GATE_FAILED.load(…)` → `std::process::exit(1)`;
- 还有一道**门禁自检**:`:288-300` 若「生效阈值已经抓不住已知回归版」(`catches_known_regression`),门禁自己先失败;
- `.github/workflows/ci.yml:107` `cargo bench --locked -p exam-engine --bench perf -- --sample-size 10`,`EXAM_PERF_BUDGET_SCALE: "1"`,而 `perf_budget.rs:201` `MAX_SCALE = 1.0` —— 阈值**只许收紧不许放宽**。

**剩下的真问题**:① 这道 job **从未在 GitHub runner 上真跑过**(token 缺 `workflow` scope,`gh auth refresh -h github.com -s workflow` 才能推);
② 绝对阈值按开发机标定,共享 runner 可能误红。
**修法不是「把 scale 调大」**(那正是 R-022 拆掉的假绿灯),而是「同一台 runner 上跟基准 commit 比」的**相对比较门禁** ——
那是**改代码 / 改门禁设计**,超出「documentation-only」边界,且没有唯一正确解。
**故不改 `ci.yml`**,只在此记录。

> ⚠ **对整合方的提示**:本 ticket **没有**碰 `.github/workflows/ci.yml`,
> 因此**不涉及** `workflow` scope 的推送限制。若后续决定改 `ci.yml`,那个 commit 必须**排在最后**
> 单独提交,且在用户跑 `gh auth refresh -h github.com -s workflow` 之前**推不上去**。

### 3.3 D-27 两份 2026-10 计划没有 `T<n>` 编号 —— **未改**

`docs/plans/2026-10-12-audit-fix.md`(用 `Step 0.1 / 1.1 / … / 3.5`)和
`docs/plans/2026-10-12-watcher-integration.md`(用 `Step 0 … Step 5`)确实 0 个 `T<n>` token,
与 `docs/agents/issue-tracker.md:9` 的「文件内用 `T<n>` 编号」约定不符。

**没改的理由**:① 这是**约定合规性**问题,不是「文档与代码矛盾」的漂移 ——
两份文件里的每个 Step 都标着状态(`✅ DONE` / `NO-OP` / `SKIP`),内容本身没有一处与代码冲突;
② 给历史计划补编号 = 改写历史工作项的标识符,会打断所有按 `Step N.M` 引用它们的地方
(`audit-fix.md` 自己的总览表 `:175`「9 ✅ + 3 ⊘/✗」和 `:182-183` 对 Step 3.4 的 NO-OP 标注都靠这个标识);
③ 审计笔记自己把它判为 **NEEDS-REVIEW**,且严重度最低。
**建议**:留给「tracker 约定」专项 ticket 处理,而不是混进一次漂移订正。

### 3.4 D-28 R-024 / R-025 的 app 测试基数互斥 —— **两份都没改**(明令排除)

`R-024:242` 说 app 从 26 → **38**,`R-025:86` 说 app 从 26 → **33**;两者基数相同、终值不同。
若线性叠加应是 45,当前实测 64。**推测**是两条分支(`fix/h3-wrongbook-atomic` / `fix/h4-app-state`)
各自从 26 起步、各记各的分支内快照。**未验证** ⇒ 不能定性成「文档矛盾」还是「分支内快照」。
**两份报告的原文一字未动**,仅在此登记,供整合方在确认合并顺序后定性。

### 3.5 其它刻意不动的

- **D-01..D-06(`CLAUDE.md`)** —— 另一个 agent 拥有,交办单明令**不碰**。
- **阶段表里的 `89/89 tests` 等历史快照** —— `README.md:114` 已声明那是「该阶段结束时的快照」,不是漂移。
- **`docs/plans/2026-10-12-audit-fix.md` 里的 `cargo test --workspace`(无 `--locked`)** ——
  那是 2026-10 各 Step 的**实测输出粘贴**(「92 passed」「95 passed」…),属于历史记录;且该文件
  **一条 `cargo fmt` 都没有**,D-24 的落点不在这里(见 §3.1)。
- **`.github/workflows/ci.yml`** —— 见 §3.2。

---

## 4. 验收

```bash
$ /usr/local/bin/cargo test --workspace --locked
test result: ok. 64 passed;  0 failed; 0 ignored; 0 measured; 0 filtered out   # exam_app
test result: ok. 0 passed;   0 failed; 0 ignored; 0 measured; 0 filtered out   # exam_cli (bin)
test result: ok. 13 passed;  0 failed; 0 ignored; 0 measured; 0 filtered out   # cli_integration
test result: ok. 191 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out   # exam_engine
# 退出码 0;合计 268 passed / 0 ignored
```

本 ticket **只改 markdown**,未触碰 `crates/**` / `scripts/**` / `.github/**`,因此门禁状态不受影响。
`git diff --stat` 见提交记录(全部落在 `*.md`)。
