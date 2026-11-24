# R-052 — `CLAUDE.md` 按当前基线再刷新一次(U6)

**Ticket**:U6(计划 `docs/plans/2026-11-24-full-project-audit.md` §2.1「U6 — CLAUDE.md 再刷新一次」)
**基线**:`audit-2026-11-24` @ `c5c6eb2`(工作树创建于 `450bd38`,交付前已 `git merge audit-2026-11-24`)
**分支**:`docs/u6-claude-md-refresh`
**日期**:2026-11-24
**工具链**:`rustc 1.99.1` / `cargo 1.99.1`(与 `rust-toolchain.toml` 一致)

---

## 0. 范围与原则

**只改 `CLAUDE.md`(仓库根)+ 本报告。** 不碰 `crates/**`、`scripts/**`、`.github/workflows/**`、`HANDOFF.md`、`README.md`。
发现的代码问题**只报告,不修**(见 §4)。

`CLAUDE.md` 是**每个新会话读的第一份文件** —— 里面的一句错话会污染后面每一个会话。所以本轮的判据不是
「读起来顺不顺」,而是「这句话在当前树上还成立吗」。**方法:先量,再读。**

### 0.1 先建立基线(全部实跑)

```bash
/usr/local/bin/cargo test  --locked --workspace                          # 逐 crate 计数
/usr/local/bin/cargo clippy --locked --workspace --all-targets -- -D warnings
/usr/local/bin/cargo fmt --all -- --check
/usr/local/bin/cargo run --locked --quiet --bin exam-cli -- --help       # 当前子命令
/usr/local/bin/cargo test --locked --workspace -- --list                 # 逐模块计数
/usr/local/bin/cargo bench --locked -p exam-engine --bench perf --no-run # bench 能编译
```

> `/usr/local/bin/cargo` 必须写绝对路径:本机 shell hook 会改写 `cargo` 并可能静默返回 0(见 `CLAUDE.md` 的
> Gotchas 第一条)。所有命令都确认了输出非空。

**实测结果(基线 `c5c6eb2`)**:

| 门禁 | 结果 |
|---|---|
| `cargo test --locked --workspace` | **281 passed / 0 failed / 0 ignored**(engine 197 + app 71 + cli 13) |
| `cargo clippy --locked --workspace --all-targets -- -D warnings` | 0 warnings(只有 `block v0.1.6` 的 future-incompat 提示,已知噪声) |
| `cargo fmt --all -- --check` | 0 行输出 ⇒ 干净 |
| `cargo bench --locked -p exam-engine --bench perf` | 编译通过,6 个 divan gate |

### 0.2 与工单口径的一处出入(必须点名)

工单说「实测 283(app 73 / cli 13 / engine 197)」。**我在 `450bd38` 与合并后的 `c5c6eb2` 上都量到的是
281(app 71 / cli 13 / engine 197)**,两次测量一致(见 §1 #3)。差的那 2 个 app 测试**不在这条分支上** ——
app 侧的改动属于并行的 U1 / U2 两个 ticket,它们的提交还没进 `audit-2026-11-24`。等 U1 / U2 合入后
这个数字会再变一次,所以 `CLAUDE.md` 里现在写的是「281 + 怎么自己重数」,而不是把某个数字说成永久事实。

---

## 1. 逐条核对表

**87 条声明**逐条对代码核验。判定口径:**true**(原样保留)= 63 · **fixed**(改错)= 13 · **added**(原文件没有、
本次新增)= 11。**deleted = 0** —— 没有一条声明是整句作废的,错的都是在原句上改成对的。

### 1.1 Crate 表与命令段

| # | 原声明 | 判定 | 证明命令 / 证据 |
|---|---|---|---|
| 1 | `exam-cli` 9 个子命令,含 `dump-cards` | true | `cargo run --bin exam-cli -- --help` → `sources/load/index/search/dump/dump-cards/cache/tick/run` |
| 2 | `exam-app` = Dioxus 0.7 desktop,5 个页面 | true | `crates/exam-app/Cargo.toml:16`;`router.rs:11-30` 5 条路由 |
| 3 | **272 tests(engine 195 / app 64 / cli 13)** | **fixed → 281(197 / 71 / 13)** | `cargo test --locked --workspace` → `71 passed` + `13 passed` + `197 passed` |
| 4 | fmt 门禁 exit 0 | true | `cargo fmt --all -- --check` → 0 行输出 |
| 5 | clippy 0 warnings | true | `cargo clippy … -D warnings` → 无 warning 行 |
| 6 | `cargo test -p exam-engine --lib search::tests::fts_hits_chinese_query` 可跑 | true | `search.rs:497` `fn fts_hits_chinese_query()` |
| 7 | `exam-app` 是 bin crate,没有 `--lib` | true | `Running unittests src/main.rs (…exam_app…)` |
| 8 | bench 有 6 个 divan gate | true | `grep -c 'divan::bench' benches/perf.rs` = 6;`--no-run` 编译通过 |
| 9 | `smoke_realdata` example 存在 | true | `crates/exam-engine/examples/smoke_realdata.rs` |
| 10 | `scripts/dump_parity.sh` 存在 | true | `ls scripts/` |
| 11 | `--data-root` 是全局 flag(`global = true`) | true | `crates/exam-cli/src/main.rs:26` |
| 12 | 缺 `--data-root` 报 `--data-root <DIR> is required for \`<sub>\`` | true | `main.rs:171` 逐字一致 |
| 13 | **`load`/`index`/`dump`/`tick`/`run` 需要 `--data-root`** | **fixed(+`dump-cards`)** | `main.rs:131/135/146/150/155/159` —— `dump-cards` 之前漏了 |
| 14 | `dump` 契约 `{source_id:{bank_id:{meta,questions[]}},"_meta":{total_questions,schema}}` | true | `cli_integration.rs` 的 5 个 `dump_*` 测试 |
| 15 | parity 默认阈值 0% | true | `dump_parity.sh:36` `THRESHOLD="${PARITY_THRESHOLD:-0.0}"` |
| 16 | `index` 索引空则非零退出;`tick`/`run` 有 source 报错则非零退出 | true | `main.rs:261` `if stats.questions == 0 { return Err(..) }`;`main.rs:535` / `main.rs:560` |

### 1.2 测试段

| # | 原声明 | 判定 | 证明命令 / 证据 |
|---|---|---|---|
| 17 | **272 tests,engine 195 / app 64 / cli 13** | **fixed → 281(197 / 71 / 13)** | 同 #3;并补上「怎么自己重数」 |
| 18 | **engine 逐模块计数** | **fixed** | `cargo test --list` → `index 30 / parse 25 / search 25 / cache 19 / scheduler 17 / types 12 / source 35 / perf_budget 26 / watcher 6 / error 2` = 197 |
| 19 | **app 逐模块计数 + 「8 files」** | **fixed → 9 files** | `cargo test --list` → `state 28 / wrongbook 12 / ui::practice 17 / atomic_write 4 / ui::common 3 / ui::settings 3 / ui::ask 2 / app 1 / ui::cards 1` = 71;**原表漏了 `app.rs`** |
| 20 | CLI 集成测试 13 个,在 `crates/exam-cli/tests/cli_integration.rs` | true | `cargo test -p exam-cli -- --list` → 13 个测试名 |
| 21 | CLI 集成测试的行为描述 | true | 13 个测试名逐个核对(`missing_data_root_flag_fails_loudly` / `dump_top_level_keys_are_registered_sources_plus_meta` / `index_fails_loudly_when_nothing_was_indexed` …) |
| 22 | GUI 测试用 `dioxus-ssr`;harness 必须是 capture-free `fn(AppState) -> Element` | true | `new_with_props` 的签名约束,原样保留 |
| 23 | `proptest` 只是 dev-dependency,绝不进发布依赖图 | true | `exam-engine/Cargo.toml:26` 与 `exam-app/Cargo.toml:46` 均在 `[dev-dependencies]` |
| 24 | 被 proptest 覆盖的纯函数清单 | true | `norm`/`stem_of`/`cjk_expand`/`join_answer_text`/`build_fts_term`/`escape_like`/`is_correct` 均存在;14 个 `prop_tests::*` |
| 25 | proptest 两个坑(`///` 注释会打断宏;helper 必须在块外) | true | `search.rs:1003` 的注释就是这条坑的现场 |

### 1.3 架构 / 模块边界

| # | 原声明 | 判定 | 证明命令 / 证据 |
|---|---|---|---|
| 26 | `Source::load` 纯,返回 `Result<LoadOutcome, EngineError>`,`outcome.issues` 是逐文件失败 | true | `source/mod.rs` trait 定义 |
| 27 | 索引库是派生数据,删了可重建 | true | 原样保留 |
| 28 | 只有 `CacheStatus::Expired` 触发重载 | true | `cache.rs` |
| 29 | 失败退避:基数 5 s,翻倍,封顶 300 s | true | `scheduler.rs:27-28` `BASE_BACKOFF_SECS=5` / `MAX_BACKOFF_SECS=300`;`:31-35` `next_backoff_secs` |
| 30 | `MAX_QUERY_BYTES = 4096` | true | `search.rs:60` |
| 31 | `MAX_JSON_BYTES = 64 MiB` | true | `source/mod.rs:153` `64 * 1024 * 1024` |
| 32 | 本仓库没有 tokio | true | `grep tokio crates/*/Cargo.toml` → 0 命中 |
| 33 | 注册了两个 source:`json_banks` / `crawl_cards` | true | 两处 `inventory::submit!`(`json_banks.rs:255`、`crawl_cards.rs:268`) |
| 34 | `inventory` 只能跑 desktop,wasm 替代品是 `linkme` | true | 原样保留(R-005) |
| 35 | `Interval` 档位 Test 1 s … Slow 60 min,且定义在 `source/mod.rs` | true | `source/mod.rs:39-48` |
| 36 | `json_banks` 跳过 `answers_*.json` / `selftest` / `*.json.bak` | true | `json_banks.rs:21-24,100-101`(还有 `<name>.bak.json` 被 `BACKUP_SUFFIX` 挡掉) |
| 37 | **`SCHEMA_VERSION = 4`** | **fixed → 5** | `index.rs:33` `const SCHEMA_VERSION: i32 = 5;` |
| 38 | 五张表 `q` / `q_fts` / `card` / `card_fts` / `meta` | true | `index.rs` 5 个 `CREATE TABLE IF NOT EXISTS` |
| 39 | FTS 用 `unicode61 remove_diacritics 2` | true | `index.rs:99,120` |
| 40 | `IndexBuilder::open` 开 WAL | true | 原样保留 |
| 41 | `rebuild` 在**一个事务**里做 init+truncate+populate | true | `index.rs:285-292`(`unchecked_transaction()` + `truncate_in_tx` + `populate_in_tx`) |
| 42 | `q_migrate` / `card_migrate` 是临时迁移助手 | true | `index.rs:62` / `index.rs:799` |
| 43 | 检索三步:精确 stem → FTS/bm25 → LIKE 兜底 | true | `search.rs:103` `search()` |
| 44 | LIKE 用 `-1000.0` 哨兵分 | true | `search.rs:69` `LIKE_FALLBACK_SCORE = -1000.0` |
| 45 | R-001(trigram 不可用)与 R-009(排序偏差) | true | 原样保留;R-009 另见 §2.2 |
| 46 | `parse.rs` 拥有 `norm`/`stem_of`/`cjk_expand` | **fixed(+`join_answer_text`)** | `parse.rs:55,136,188,198`;原表漏了 `join_answer_text` |
| 47 | `types.rs` 拥有 `BankId`/`QuestionId`/`Question`/`CardItem`/`QuestionType` | **fixed(+`BankOption`)** | `types.rs:152` `pub options: Vec<BankOption>` |
| 48 | `error.rs` 拥有 `EngineError`(thiserror) | **fixed(+`from_source`)** | `error.rs:85` `pub fn from_source<E>(msg, source) -> Self` |
| 49 | `source/crawl_cards.rs`:`crawl/` → cards | **fixed(+`_src` → `CardItem.source_note`)** | `crawl_cards.rs:163` `#[serde(default, rename = "_src")]` |
| 50 | `search.rs`:`SearchQuery` → hits | **fixed(+`search_cards`)** | `search.rs:103` / `search.rs:240` |

### 1.4 `exam-app` 段

| # | 原声明 | 判定 | 证明命令 / 证据 |
|---|---|---|---|
| 51 | `main.rs` → `dioxus::launch(App)`;`app.rs` 提供 `AppState` + 主题 + `APP_CSS` | true | 原样保留 |
| 52 | 5 条路由 + `/` 重定向 + `/:..segments` 404 | true | `router.rs:11-30` |
| 53 | `AppState` 的 7 个字段(含 `watcher: Arc<Mutex<Option<WatcherSlot>>>`) | true | `state.rs:197-208` |
| 54 | `Connection` 是 `Send` 但不是 `Sync` ⇒ 用 `Arc<Mutex<Option<Connection>>>` | true | 原样保留 |
| 55 | 共享模型是 Dioxus context 而非 signal | true | 原样保留 |
| 56 | `ui/` 一页一文件 | true | `ls crates/exam-app/src/ui/` → ask/cards/common/mod/practice/settings/shell/wrong |
| 57 | `wrong.rs` 导出到 `~/Desktop/exam-wrong.json` | true | `ui/wrong.rs:31-32` |
| 58 | `wrongbook` 落在 `~/Library/Application Support/exam-lookup-rs/wrong.json` | true | `wrongbook.rs:317-318`(`dirs::data_dir()`) |
| 59 | 设置落在 `…/exam-lookup-rs/settings.json`(`dirs::config_dir()`) | true | `state.rs` |
| 60 | **`default_data_root()` 回退到 `<home>/exam-lookup`** | **fixed → `<home>/x_videos-dowloads/exam-lookup`** | `state.rs:123-131` `home.join("x_videos-dowloads").join("exam-lookup")` —— 原文少了一级目录 |
| 61 | `EXAM_LOOKUP_DATA_ROOT` 优先 | true | `state.rs:85` `ENV_DATA_ROOT = "EXAM_LOOKUP_DATA_ROOT"` |
| 62 | GUI 不用 `Scheduler` / `CacheStore`;只用 search/search_cards/watch/rebuild | true | `crates/exam-app/` 零引用 |
| 63 | watcher 300 ms debounce | true | `state.rs:460` `watch(&data_root, Duration::from_millis(300))` |
| 64 | `rebuild_index` 用 `try_lock`,并发时返回 `RebuildError::RebuildInProgress` | true | `state.rs:372-376` |
| 65 | 错误是类型化的;`classify_rebuild_result` → `RebuildOutcome` | true | `state.rs:589` / `state.rs:607` |
| 66 | `ui/common.rs`:`SearchExecutor` 250 ms 防抖 + `DbStatusBanner` | true | `common.rs:22` `SEARCH_DEBOUNCE_MS = 250`;`:42`;`:119` |
| 67 | `atomic_write.rs`:`write_atomic` 临时文件 + rename | true | 原样保留 |

### 1.5 Gotchas 段

| # | 原声明 | 判定 | 证明命令 / 证据 |
|---|---|---|---|
| 68 | 别裸敲 `cargo`;用 `/usr/local/bin/cargo`;仓库脚本里的 `cargo` 是故意的 | true | 原样保留 |
| 69 | 树是 rustfmt-clean 的;`rust-toolchain.toml` 锁 `1.99.1` | true | `rust-toolchain.toml:11-13`;`cargo fmt --check` 0 行输出 |
| 70 | Dioxus 没钉死(`0.7.9` caret → lockfile `0.7.10`) | true | `Cargo.toml:16` + `Cargo.lock` |
| 71 | `build_index` 封顶 21.0 ms | true | `perf_budget.rs:322` `limit_ms: 21.0` |
| 72 | 锚点 `16.845` / `24.622`;`search_fts` 2.5 ms、`search_like` 3.0 ms | true | `perf_budget.rs:290,296,330,336` |
| 73 | **「旧的 28 ms / 35 ms 来自别的机器」** | **fixed(+关键后果)** | `perf_budget.rs:300-310`:28 ms 是 2026-11-04 另一台机器标的。**旧阈值会漏掉历史回归** —— 回归版实测 24.622 ms < 28 但 > 21;另 `ci.yml:93-102` + `MAX_SCALE = 1.0`(`perf_budget.rs:201`)⇒ CI 跑的就是 21.0 ms,共享 runner 慢 1.25× 就误红 |
| 74 | `cargo test` 编译 example 但不跑;`smoke_realdata` 是真实 1768 题语料的唯一消费者 | true | `README.md:9-10` 1768 题;`search.rs:68` 同数 |
| 75 | `origin/HEAD` 指向 `audit-fix-2026-10-12` | true | `git symbolic-ref refs/remotes/origin/HEAD` → `origin/audit-fix-2026-10-12` |
| 76 | GitHub token 缺 `workflow` scope;到 github.com 的网络不稳 | true | 原样保留 |
| 77 | `block v0.1.6` future-incompat 提示是预期噪声 | true | 每次 cargo 命令都出现 |

### 1.6 文档段

| # | 原声明 | 判定 | 证明命令 / 证据 |
|---|---|---|---|
| 78 | `docs/agents/issue-tracker.md` 是唯一入口 | true | 文件存在,内容核对一致 |
| 79 | ticket 在 `docs/plans/<日期>-<主题>.md` 里用 `T<n>` 编号 | true | `docs/plans/` 5 个文件 |
| 80 | 报告 `R-<NNN>` 三位递增、**不复用**;缺号不补 | true | `ls docs/reports/`(现到 R-049) |
| 81 | `R-COVERAGE.md` / `R-PERF.md` / `R-FINAL.md` 是汇总 | true | `ls docs/reports/` |
| 82 | `HANDOFF.md` 是新会话第一份该读的文件 | true | 文件存在(35 KB) |

### 1.7 本次新增(原文件完全没有的事实)

| # | 新增事实 | 为什么要加 |
|---|---|---|
| 83 | `scripts/recall_diff.py` + R-044 检索召回基线(960 条查询 / 0 条召回缺陷 / 601 条差异逐条归因 / R-033 的 275/1571 = **17.5%**) | R-009 从「已知偏差、无基线」变成了**有基线**。以后有人问「CJK 分词到底有多糟」,答案是量出来的 17.5%,不是猜测 |
| 84 | `CardItem.source_note`:归属说明(crawl JSON 的 `_src`)**有自己的字段**,不进 `tags` | `tags` 是分类命名空间,把归属塞进去会污染卡片检索与展示 |
| 85 | `EngineError::from_source`:保类型;`other(format!(..))` 会把类型拍平丢掉 | `downcast_ref` 能不能找回原始错误,取决于这一步 |
| 86 | schema v5 的 `q.options` 列(R-049) | v1→v5 是为什么 schema 版本会动;v5 之前选项在建索引时被静默丢掉 |
| 87 | parity 门禁覆盖**三个维度**(questions / cards / merged answers)、6 步、**自测先跑** | 之前只说了 cards 是「third dimension」,没说清自测前置 —— 自测没先过,后面的「绿」没有意义 |

### 1.8 计数汇总

| 判定 | 条数 |
|---|---|
| true(原样保留,未动措辞) | 63 |
| fixed(原文有错,已改对) | 13 |
| added(原文件没有,本次新增) | 11 |
| deleted(整句作废) | **0** |
| **核对总数** | **87** |

---

## 2. 改了什么

### 2.1 改错的 13 条(最重要的三条)

1. **`SCHEMA_VERSION = 4` → `5`** —— 写错版本号,会让下一个人以为 `q.options` 还不存在。
2. **`<home>/exam-lookup` → `<home>/x_videos-dowloads/exam-lookup`** —— 少了一级目录,照着拼路径必然落空。
3. **测试数 272 → 281** —— 顺带把逐模块计数全部重算(原表的 app 侧还漏了 `app.rs` 这个文件)。

### 2.2 新增的 11 条(未来会话最需要的)

见 §1.7。其中三条是工单点名的:`recall_diff.py`、`CardItem.source_note`、`EngineError::from_source`。
另外补了 perf 阈值的**后果链**(旧 28 ms 漏回归 → 21.0 ms 重新标定 → CI 因 `MAX_SCALE = 1.0` 跑同一个
21.0 ms → 共享 runner 慢 1.25× 就误红),以及**两个数据根环境变量不一样**这件事:
GUI 读 `EXAM_LOOKUP_DATA_ROOT`,脚本和 `smoke_realdata` 读 **`EXAM_DATA_ROOT`** —— 设错一个对另一个毫无作用。

### 2.3 行数

`CLAUDE.md`:**265 行 → 297 行**(上限 ~300)。新增的是「未来会话用得上的事实」,删的是**没有一条声明需要整句作废**。

---

## 3. 自检

- [x] `cargo test --locked --workspace` → 281 passed / 0 failed / 0 ignored(合并 `c5c6eb2` 后**重跑**过)
- [x] `cargo clippy --locked --workspace --all-targets -- -D warnings` → 0 warnings
- [x] `cargo fmt --all -- --check` → 0 行输出
- [x] `cargo bench --locked -p exam-engine --bench perf --no-run` → 编译通过
- [x] 交付前 `git merge audit-2026-11-24`(快进到 `c5c6eb2`,只动了一个 plan 文档,不影响任何测量)
- [x] 只改了 `CLAUDE.md` + 本报告;**没有**碰 `crates/**` / `scripts/**` / `docs/**`(除本报告)/ `HANDOFF.md` / `README.md` / `.github/workflows/**`
- [x] 没有跑 `cargo fmt --all`(只跑了 `--check`)
- [x] 没有 push

---

## 4. 发现但**没有**修的问题(报给集成分支)

### 4.1 两个数据根环境变量名不一致 —— 建议归到 U1/U5

| 消费方 | 环境变量 |
|---|---|
| GUI(`state.rs::ENV_DATA_ROOT`) | `EXAM_LOOKUP_DATA_ROOT` |
| `scripts/recall_diff.py` / `scripts/dump_parity.sh` / `examples/smoke_realdata.rs` | `EXAM_DATA_ROOT` |

两边默认值倒是同一个(`<home>/x_videos-dowloads/exam-lookup`),但**设错一个对另一个毫无作用** —— 这是很容易
踩的坑。本轮只在 `CLAUDE.md` 里写明了,没有改代码(超出本 ticket 的文件范围)。

### 4.2 perf 阈值仍然机器相关 —— **U7 已经在计划里**

`perf_budget.rs:201` `MAX_SCALE = 1.0` 意味着 CI 的 `perf` job 用的就是 21.0 ms。共享 runner 只要比开发机
慢约 1.25× 就误红(2026-11-04 审计 T2 记录当时慢 1.66×)。计划 §2.1 的 **U7** 就是这件事,本轮没有重复开工。
本报告只把「为什么 21.0 ms 会被 CI 直接执行」这条因果补进了 `CLAUDE.md`。

### 4.3 工单口径与实测差 2 个 app 测试

工单写 283,实测 281(见 §0.2)。差的 2 个属于并行的 U1 / U2,还没进 `audit-2026-11-24`。**合入 U1 / U2 后
`CLAUDE.md` 里的 281 需要再更新一次** —— 这也是本轮在测试段补上「怎么自己重数」的原因。

### 4.4 报告 ID 跳号

本文件用 `R-052`(工单指定的文件名)。现有报告到 `R-049`,`R-050` / `R-051` 从未存在 —— 按
`docs/agents/issue-tracker.md` 的约定,缺号不补、不复用,故保持 `R-052` 不变。

---

## 5. 证据索引

| 证据 | 位置 |
|---|---|
| 基线提交 | `audit-2026-11-24` @ `c5c6eb2` |
| 本轮分支 | `docs/u6-claude-md-refresh` |
| 逐条核对表 | 本文 §1(87 条,每条带证明命令) |
| 测量命令 | 本文 §0.1 |
| 相关报告 | `R-039`(门禁能变红)、`R-041`(上一轮文档漂移)、`R-044`(检索召回基线)、`R-049`(选项被丢)、`R-PERF`(perf 基线) |
| 相关计划 | `docs/plans/2026-11-24-full-project-audit.md` §2.1 U6 / U7 |
