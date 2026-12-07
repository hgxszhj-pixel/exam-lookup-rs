# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## 项目一句话

`exam-lookup-rs` = Python 备考台 `x_videos-dowloads/exam-lookup`(题库 + 问答材料 + Web UI)的 Rust 重写,
引擎设计借鉴 `newsnext/newsnow`。Python 项目是**只读数据源**,Rust 侧只消费它产出的 JSON。

- 三 crate:`exam-engine`(纯 lib)/ `exam-app`(Dioxus 0.7.9 desktop)/ `exam-cli`(clap)
- 代码注释与文档用**中文**,标识符用英文 —— 保持一致
- Rust 工具链下限 `rust-version = "1.80"`(`Cargo.toml` workspace 段)

## 常用命令

```bash
# 构建 / 测试 / lint(验收门:三者全绿)
cargo build --workspace
cargo test  --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
cargo fmt --all --check    # 提交前门禁(.githooks/pre-commit 也跑这个)

# 单个测试 / 单模块
cargo test -p exam-engine rebuild_is_idempotent                        # 子串匹配
cargo test -p exam-engine -- --exact index::tests::rebuild_is_idempotent # 全路径
cargo test -p exam-engine --lib source::                                # 模块内全部
cargo test -p exam-app --lib ssr_tests                                  # Dioxus UI 结构测试

# 性能门(6 个 divan gate,R-PERF 阈值表见 docs/reports/R-PERF.md)
cargo bench --bench perf

# 真实数据 E2E smoke(rebuild → 3 条查询 → 退出码 0/1)
cargo run -p exam-engine --example smoke_realdata -- <data_root> <db_path>

# CLI
cargo run --bin exam-cli -- sources
cargo run --bin exam-cli -- --data-root <data_root> load --source json_banks
cargo run --bin exam-cli -- --data-root <data_root> index --out questions.db --rebuild
cargo run --bin exam-cli -- search --db questions.db "高空作业"
cargo run --bin exam-cli -- --data-root <data_root> dump /tmp/rust_dump.json

# GUI
cargo run --bin exam-app

# Rust ↔ Python dump parity(需 Python 侧 exam-lookup 可读)
bash scripts/dump_parity.sh <exam-lookup-root> /tmp/exam-parity
```

`data_root` 默认值硬编码在 `crates/exam-app/src/state.rs::default_data_root()`
(`/Users/hgxszhj/x_videos-dowloads/exam-lookup`);CLI 则**必须**显式传 `--data-root`,
否则 `resolve_data_root` 直接报错(`load` / `index` / `dump` / `tick` / `run` 都需要)。

## 架构

```
x_videos-dowloads/exam-lookup/   ← 只读,Python 产出
  banks/*.json  crawl/*问答.json
        │ Source::load(data_root)
        ▼
exam-engine (lib)
  source/  inventory 自动注册 → Vec<LoadResult>
  index.rs JSON → SQLite(q / card / q_fts / card_fts / meta)
  search.rs FTS5 + LIKE 兜底
  parse.rs norm / stem_of / cjk_expand
  scheduler.rs + cache.rs  6 档 Interval + 三态缓存 + 失败退避
  watcher.rs notify-debouncer-mini 文件监听
        │
   ┌────┴─────────────┬──────────────────────┐
exam-cli (clap)   exam-app (Dioxus 0.7.9)
                   /ask /practice /cards /wrong /settings
```

### exam-engine 模块边界(`docs/architecture.md` 有一份权威表)

| 模块 | 做什么 | 明确不做 |
|---|---|---|
| `types.rs` | newtype(`BankId` / `QuestionId`)+ DTO | 不解析 |
| `error.rs` | `EngineError`(thiserror) | 不静默吞错 |
| `source/*` | 读 JSON → `Vec<LoadResult>` | **不写 SQLite** |
| `index.rs` | `LoadResult` → SQLite INSERT | 不解析 |
| `search.rs` | `SearchQuery` → hits | 不存结果 |
| `scheduler.rs` | Interval → 调度时机 | 不解析 |
| `cache.rs` | 三态 + SQLite 持久化 | 不读源 |

### Source 注册表(newsnow 的 glob 模式)

每个 `source/*.rs` 用 `inventory::submit!` 注册一个 `&'static dyn Source`:
加一个新 source = **新建一个文件 + 一行 `submit!`**,不改任何注册表代码
(`docs/engine-design.md` 末尾有完整示例)。`all_sources()` 同时供 CLI / GUI / scheduler 使用。

现有两个:`json_banks`(读 `banks/*.json`,跳 `answers_*.json` / `selftest` / `*.json.bak`)、
`crawl_cards`(读 `crawl/*问答*.json`,产出 `CardItem` 而非 `Question`)。

## 关键不变量与坑(改代码前先看这里)

1. **`stats.questions` / `stats.cards` 是输入计数,不是 DB 行数。**
   `insert_load_result` 里 `+=1`,同 id 会被 `INSERT OR REPLACE` 覆盖。
   DB 真实行数必须用 `IndexBuilder::stats()`(走 `COUNT(*)`)。

2. **`rebuild` 是 fail-fast,不是容错。**
   `populate` 用 `?` 短路 —— 任一 source 失败 → 整个 rebuild 返回 `Err`。
   - `banks/` 存在但为空 → 成功,stats 全 0
   - `crawl/` 存在但为空 → 成功
   - `data_root` 下两个子目录都缺 → `Err(EngineError::Schema)`
   这是刻意选择(避免静默丢数据),改之前先确认要不要改语义。

3. **CJK 没有 trigram。**
   `rusqlite` 的 `bundled` feature 不含 trigram tokenizer。降级方案(R-001):
   写入时 `cjk_expand` 把汉字间加空格 → FTS5 `unicode61` 按字切分;
   查询三段式(`search.rs::search`):**stem 精确 → FTS5 bm25 → LIKE n-gram 兜底**。
   `LIKE` 兜底按 `length(nq)` 升序,不是 bm25 —— 与 Python `solve.py::lookup` 有已知排序偏差(R-009)。

4. **`rusqlite::Connection` 是 `Send` 但非 `Sync`。**
   跨线程共享必须 `Arc<Mutex<Option<Connection>>>`。
   **不要** `unsafe impl Sync`(audit P0 已删除,`cache.rs` 里改成了 `Arc<Mutex<CacheStore>>`)。

5. **解析不引入 `regex` crate。**
   `norm()` / `stem_of()` 全是 char-by-char 扫描,标点集 `PUNCT_CHARS` 与 Python `_PUNC` 严格对齐。
   改动这里会直接影响与 Python 侧的一致性。

6. **`Source::load` 必须无副作用。** 写 SQLite 是 `IndexBuilder` 的责任,source 层只读文件。

7. **调度失败会退避。**
   `ScheduleEntry` 带 `attempts` + `next_retry_at`;退避序列 5→10→20→40→80→160→300 秒(封顶)。
   `due_indices` 顶部先判 `now < next_retry_at` → skip。成功一次即清零。

8. **`AppState` 是 `Clone`**(内部全是 `Arc`),多个 closure 共享同一份状态时要 `.clone()`。
   `rebuild_index` 用 `try_lock`(`Arc<Mutex<()>>`),锁不上立刻返 `"已有重建在进行"`,不阻塞 UI。

9. **`AppSettings` 用 `RawSettings` 中转落盘**,新字段必须加 `#[serde(default)]` 兼容旧 `settings.json`。
   路径:`~/Library/Application Support/exam-lookup-rs/`(settings.json / wrong.json,经 `dirs` crate)。

10. **watcher 生命周期**:`DataRootWatcher` 必须由**消费线程**持有(Drop 即停 OS watcher),
    不能塞进 handle slot;消费线程用 `rx.recv_timeout(500ms)` 轮询 `watcher_enabled` 退出。
    `data_root` 变更后要强制重启 watcher → 走 `AppState::sync_watcher`,不是 `ensure_watcher`(后者幂等 no-op)。

## 调试与收尾的检查点

1. **同一个错误第二次出现** → 先写下**修正后的假设**再动手。连续两次同样失败说明假设错了,不是实现错了。
2. **动手改之前** → 让一个**只读** subagent 独立看一遍失败路径(`trace` 追失败路径 / `tests` 读失败与期望 /
   `diff` 看补丁与受影响的调用方)。价值不在于更便宜(本机三个模型档位是同一个),而在于**它不带你那份假设**;
   用 `superpowers:dispatching-parallel-agents` 起。
3. **宣布完成之前** → 说清楚**哪些检查过了、哪些还没验**。门禁是上面那四条命令,不是"看着对"。
4. **上下文快满时,写 `HANDOFF.md` 再 `/clear`,不要 `/compact`。** 把当前阶段、已改文件、
   验收命令的输出、下一步写进 `HANDOFF.md`,然后开新会话接着干 —— harness 压缩会丢细节,
   模型自己写的文件不会。思路同 MSRA 的 Freehand(让模型自己维护 `transcript.json`)。
5. **跑全量 `cargo` 命令时显式给足 Bash timeout。** `cargo test --workspace` /
   `cargo bench --bench perf` 常撞默认上限,整轮白烧 —— 调用时显式带 `timeout: 600000`。

原始形态是 Claude Code 的 `--advisor`(顾问读完整对话,含失败的尝试与工具结果);本机用不了
(`ANTHROPIC_BASE_URL` 指向 minimaxi 网关,而 advisor 是 Anthropic 服务端的 server tool;且顾问须不低于主模型,
MiniMax-M3 不在可接受的主模型表内)—— 只读 subagent 是等价替代,详见 `HANDOFF.md` 第 21 节。

## 新增一个 source

1. 新建 `crates/exam-engine/src/source/<name>.rs`,实现 `Source` trait(`id` / `display_name` / `interval` / `load`)。
2. 文件底部加 `inventory::submit!(SourceEntry { source: &INSTANCE });`
3. 在 `source/mod.rs` 加 `pub mod <name>;`
4. `load` 返回 `Vec<LoadResult>` —— 题库 source 填 `questions`,材料 source 填 `cards`。
5. CLI / GUI / scheduler 自动可见,无需改注册表代码。

## 测试约定

- **全部 inline `#[cfg(test)] mod tests`**,没有独立的 `tests/` 集成测试目录(`tests/fixtures/` 是空的)。
- 引擎层用 `tempfile::tempdir()` 造临时 `banks/` + `crawl/` 目录,再 `IndexBuilder::open_in_memory()`。
- **UI 测试用 `dioxus-ssr` 做结构化断言**(不是 golden file):`VirtualDom::new_with_props(harness, state)`
  + `render(&dom)`,断言关键文案存在 / 互斥文案不存在。参照 `crates/exam-app/src/ui/settings.rs::ssr_tests`。
  注意 Dioxus 0.7 的约束:`VirtualDom::new` 只接无 capture 的 fn pointer,必须包一层 `fn(AppState) -> Element`。
- 性能测试是 `divan` bench(`crates/exam-engine/benches/perf.rs`),6 个 gate,阈值见 `docs/reports/R-PERF.md`。
- 测试总数见 `HANDOFF.md`(最近一次记录:129 passed)。

## 文档与报表约定

- **每个不可绕过的决策留一条 `docs/reports/R-0NN.md`**,代码注释里用 `R-0NN` 引用(R-001 CJK 降级 /
  R-007 不重试 / R-009 排序偏差 / R-PERF 性能阈值 …)。发现新坑 → 新开一条 R-0NN,别只在代码里写。
- `HANDOFF.md` 是**交接入口**:当前状态、已落档阶段、关键文件、验收命令、踩坑记录。新会话先读它。
- `docs/architecture.md`(数据流 + 模块边界 + 不变量)、`docs/engine-design.md`(newsnow → Rust 映射 +
  取舍理由)、`docs/port-from-python.md`(Python → Rust 逐文件落位 + 有意不移植清单)。
- `docs/plans/` 放多步计划,格式:每步 **Verify → Fix → Regression**,
  Regression 一律跑 `build && test && clippy --all-targets -- -D warnings`。

## 工作区现状

- **pre-commit 门禁**:`.githooks/pre-commit` 跑 `cargo fmt --all --check` +
  `cargo clippy --workspace --all-targets -- -D warnings`;没有 staged `.rs` 就跳过,`SKIP=1` 可绕过。
  需在主 checkout 执行一次 `git config core.hooksPath .githooks` 才会生效
  (全局 `core.hooksPath` 指向的 lefthook 二进制已失效,会打印 `Can't find lefthook in PATH` 后 exit 0)。
- **目录级说明书**:根 `CLAUDE.md` 管跨 crate 的部分;`crates/exam-engine/CLAUDE.md` 只在改 engine 时
  按需加载(engine 的模块边界 + 5 个坑)。新增 crate 时照这个模式加一份。
- 分支:`main` / `audit-fix-2026-10-12`(PR #1,已 merge)/ `worktree-audit-fix-2026-11-04`。
  `audit-fix-2026-11-04` 分支上有 `rust-toolchain.toml`(pin `1.99.1`)+ CI workflow;`main` 上没有。
- `.claude/` 与 `*.db` 都在 `.gitignore` 里,不要提交。
- 真实数据规模(用于判断性能与规模):21 banks / 1760 题 / 1278 cards,rebuild ≈ 0.37s。

## Agent skills

### Issue tracker

工作票落在本地 Markdown(`.scratch/<feature>/`),不用 GitHub Issues —— 本机 `gh` 未认证。
见 `docs/agents/issue-tracker.md`。

### Triage labels

五个角色沿用默认字符串(`needs-triage` / `needs-info` / `ready-for-agent` /
`ready-for-human` / `wontfix`),以 ticket 文件顶部的 `Status:` 行记录。
见 `docs/agents/triage-labels.md`。

### Domain docs

单上下文(single-context):本 repo 的决策与术语载体是 `docs/architecture.md` +
`docs/engine-design.md` + `docs/reports/R-0NN.md`(本 repo 的 ADR 层)。
见 `docs/agents/domain.md`。
