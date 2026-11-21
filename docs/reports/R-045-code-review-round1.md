# R-045 — code review 整改轮(第 1 轮,Standards 轴)

**轮次**:2026-11-21 code review 整改轮(第 1 轮)
**集成分支**:`audit-2026-11-20`
**来源**:两轴 code review(`mattpocock-skills:code-review`)的 **Standards 轴**发现项
**范围**:只修「有据可查的违规 / 明确缺陷」;需要人工判断的项**不在本轮**,留给集成者裁决

---

## 1. 逐项处理

### 文档漂移

| ID | 问题 | 改法 | 位置 |
|---|---|---|---|
| **A1** | 四份文档里的测试数停在 **268(engine 191)**,而分支实况是 **272(engine 195)** —— 差在 R-040(engine 清理,+4)落地后没人回头改文档 | **重新从代码推导**(不采信任何二手数字):`cargo test --locked --workspace` 实跑 + `cargo test --lib -- --list` 逐模块点名 | `CLAUDE.md:23,52,54-57` · `README.md:8,116,144` · `HANDOFF.md:16,409` · `docs/architecture.md:16,36` |
| **A2** | `CLAUDE.md` 的模块边界表还列着 `parse_options` —— R-040 已把它连同 `to_bank_options` / `norm_borrowed` 一起删掉,模块文档也改写成「**选项不在这里解析**」 | 删掉 `parse_options`;「不可做」列改成「parse options(选项走结构化字段)」 | `CLAUDE.md:103` |
| **A3** | `CLAUDE.md` 的 `AppState` 清单还列着 `loading: Arc<AtomicBool>` —— `state.rs` 已删 | 删掉该字段 | `CLAUDE.md:166` |
| **A4** | 「8 个子命令」已变成 **9**(`Cmd::DumpCards` 是本轮新增) | 改成 9 个并补上 `dump-cards`;架构图的 CLI 那一格重排成 4 行(加 `dump-cards`) | `CLAUDE.md:16` · `docs/architecture.md:16,27-29,37` |
| **A6** | 「永远不要裸跑 `cargo`」这条规则和 `scripts/dump_parity.sh` 里的裸 `cargo` 看起来矛盾 | **改文档,不改脚本**:规则管的是「**你在会话里敲的命令**」(改写发生在 shell hook 里,只拦命令行输入);仓库脚本里的普通 `cargo` 是**故意的** —— 脚本要能换机器、换 CI 跑,写死本机绝对路径反而跑不了 | `CLAUDE.md:225-230` |

> **A1 的推导过程**(逐个数字都有出处,不是估的):
> - 总数:`cargo test --locked --workspace` 实跑 → engine 195 / app 64 / cli 13 = **272**,`#[ignore]` 0。
> - engine 逐模块:`cargo test -p exam-engine --lib -- --list` → `cache` 19 · `error` 2 · `index` 28 · `parse` 25 · `perf_budget` 26 · `scheduler` 17 · `search` 25 · `source` 35 · `types` 12 · `watcher` 6 = 195(12 个文件)。
> - app 逐模块:`cargo test -p exam-app -- --list` → `atomic_write` 4 · `state` 26 · `wrongbook` 11 · `ui` 23(ask 2 / cards 1 / common 3 / practice 15 / settings 2)= 64(8 个文件)。
> - 静态 `#[test]` 计数比实跑多 1:`search.rs:1004` 注释里有一处「`#[test] fn name(pat in strategy)`」是**示例文本**,不是用例 —— `R-041` 里也记过同一个坑。
> - `HANDOFF.md` 的历史串改成「248(2026-11-16)→ 268(2026-11-20)→ **272 R-040 引擎清理 +4**」,与 `docs/reports/R-040-engine-cleanup.md:37`(「测试数:268 → **272**」)对得上。

### Python 脚本

| ID | 问题 | 改法 | 位置 |
|---|---|---|---|
| **A7** | `recall_diff.py` 把开发者家目录硬编码成 `--data-root` 兜底 —— 违反仓库「**派生,不硬编码**」的规矩 | 新增 `default_data_root()`:**环境变量非空才用**,否则 `<home>/x_videos-dowloads/exam-lookup`(与 Rust 侧 `default_data_root_from` 同款判据)。`EXAM_DATA_ROOT` 覆盖照旧 | `scripts/recall_diff.py:1054-1065,1071-1075` |
| **B6** | `FAMILIES` 里每族的条数被丢弃成 `_n`(从不生效);8 个族名在 `derive_queries` 里又**重写了一遍**;`:717` 还重写了两个混排族名 ⇒ **只往 `FAMILIES` 加一族,报告会静默显示 0 条** | 族名单**只写在 `FAMILIES` 一处**;`derive_queries` 改成**按 `FAMILIES` 逐族遍历**(族名不再重写);每族实现放进 `builders` 登记表,并在运行时断言「登记表 == `FAMILIES`」,对不上就**显式报错**而不是静默 0(不可测 ≠ 零值);每族条数从 `FAMILIES` 读(`--queries-per-family` 可全局覆盖);`MIXED_FAMILIES` 由 `FAMILIES` 派生 | `scripts/recall_diff.py:93-112,367-506,783,813,906` |
| **B7** | `_py_lookup = None` 是死变量(真正在用的是 `py_lookup` 函数) | 删掉 | `scripts/recall_diff.py:822` 附近(原 `:759`) |
| **B8** | `classify()` 收下 `py_score` 却从不看它 | 删掉该形参(评分门槛在 `py_lookup` 里已经生效:低于 floor 时 `py_key` 就是 `None`),并把理由写进 docstring | `scripts/recall_diff.py:533-548,685` |
| **B11** | `compare_answers()` 返回了一个从 `compare_cards()` 抄来的 `"total_cards": {}` —— 从没人读 | 删掉该键 | `scripts/parity_check.py:749-755` |
| **B12** | `rust_like_match` 的注释说「SQL 与 `try_like` 一致」,但 `try_like` 现在多了 `AND (? IS NULL OR src = ?)` | 注释改成如实描述:LIKE 谓词相同,后半段是**可选的 bank 过滤**(bank 为 NULL 时恒真 ⇒ 本脚本不传 bank,故省略) | `scripts/recall_diff.py:338-347` |
| **B13** | `dump_cards.py` 用手搓 `sys.argv` + `os.path`,而同目录、同一批跑的 `dump_banks.py` 已经改成 `argparse` + `pathlib` ⇒ 两个脚本风格分裂 | `dump_cards.py` 改成 `argparse`(位置参数 `data_root` / `out`,命令行接口不变)+ `pathlib` | `scripts/dump_cards.py:27-30,64-121,124-160` |
| **B15** | `out_dir` 自动建的临时目录**从不清理**(只清 `work_dir`),产物落在一个没人知道的路径 | 把产物目录**明说出来**:建完就打印 `[产物] 输出目录:<path>`(`--out-dir` 指定的也打印) | `scripts/recall_diff.py:1106-1108` |

### Rust

| ID | 问题 | 改法 | 位置 |
|---|---|---|---|
| **B3** | `run_tick` 与 `run_scheduler` 里各抄了一份「收集失败的 source → `Err`」 | 抽一个 `failed_source_ids(&[TickOutcome]) -> Vec<&str>`(判据只有一条:`TickOutcome.error` 非空),两处都调它。**报错文案保持原样**(集成测试 `tick_fails_loudly_when_a_source_fails` 断言 stderr 含「刷新失败」) | `crates/exam-cli/src/main.rs:501-508`(helper)· `:534` · `:560` |
| **B14** | 同一个 diff 删掉了 `state::now_secs` 这份重复实现,却在 `index.rs` 里又**逐字抄了一份** 5 行的 `now_secs`(而 `index.rs` 自己的测试调的是 `crate::cache::now_secs()`) | `now_iso8601()` 改调引擎里**唯一**的 `crate::cache::now_secs()`,抄的那份连同它的 `use std::time::{SystemTime, UNIX_EPOCH}` 一起删掉 | `crates/exam-engine/src/index.rs:930-936` |

### 顺带(同一处缺陷类,顺手对齐)

- `crates/exam-cli/src/main.rs:3-13` —— 模块文档只列了 5 个子命令(本轮新增的 `dump-cards` 也不在里面)。补成完整 9 个。
- `HANDOFF.md:70` —— 关键文件索引里同样写着「CLI 8 个子命令」,改成 9。

---

## 2. 验收

```bash
cargo test  --locked --workspace
  engine 195 passed · app 64 · cli 13 = 272 passed;0 failed;0 ignored

cargo clippy --workspace --all-targets -- -D warnings   # exit 0
cargo fmt --all -- --check                              # exit 0

bash scripts/dump_parity.sh <data-root> /tmp/cr1-parity  # rc=0
  [1/6] 门禁自测(必须能变红)...✅
  [2/6] Python dump ...
  [3/6] Rust dump ...
  [4/6] 题目级比较 ...✅ parity OK
  [5/6] 卡片级比较(T7)...✅ parity OK
  [6/6] 合并答案比较(T8)...✅ parity OK
  ✅ parity 流程全部通过(题目级 + 卡片级 + 合并答案 + 门禁自测)

python3 scripts/recall_diff.py --data-root <data-root> --out-dir /tmp/cr1-recall
  [queries] 派生 960 条查询
  [mirror] 960 条查询 → same_top1=359 py_in_topn=21 disjoint=12 rust_only=568 py_only=0 both_empty=0 · 缺陷 0
  [full]   960 条查询 → same_top1=331 py_in_topn=32 disjoint=29 rust_only=568 py_only=0 both_empty=0 · 缺陷 0
  ✅ 未发现「语料里有、Rust 却零命中」的召回缺陷
```

**回归对照(改前 vs 改后,同一份真实语料、同一 seed)**:

| 产物 | 改前 | 改后 | 结论 |
|---|---|---|---|
| `recall_diff.py` 派生查询 | 960 条,mirror/full 分类计数如上 | **逐条相同**(两份 `recall_diff.json` 逐字段比对,只差临时库路径) | 族重构没有动抽样顺序 ⇒ 基线数字仍然有效 |
| `dump_cards.py` 产物 | 1278 张卡片 / 5 个 bank | **逐字节相同** | `argparse`+`pathlib` 改写没有动语义 |
| `cargo test` 总数 | 272(engine 195 / app 64 / cli 13) | 272 | 没增删用例(重构,不加不减) |

**「能让它红」的用例**(B6 的族登记表断言 —— 门禁类改动必须有反证):

```python
# 模拟「往 FAMILIES 加一族但忘了在 derive_queries 里实现」
m.FAMILIES = m.FAMILIES + [('brand_new_family', 5, '测试用', False)]
m.derive_queries(corpus, elig, norm, None, 1)
# → ValueError: 查询族登记表与实现不一致:只登记未实现=['brand_new_family'],只实现未登记=[]
```

改前:这一族会**静默报 0 条**(不可测 ≠ 零值);改后:显式报错。

`parity_check.py --self-test` 仍然全部能红(8 条变异全部 rc=1、3 条一致样本 rc=0、
1 条「顺序维度不可测」判红)—— 本轮没碰门禁逻辑,但删了 `compare_answers` 的一个死键,
顺手确认自测没被带坏。

---

## 3. 没做的(留给集成者裁决 —— 评审里明确列为「需人工判断」的项)

- `scripts/recall_diff.py`(1154 行)/ `scripts/parity_check.py`(1399 行)超仓库 800 行上限。
- 5 处重复的 `AND (? IS NULL OR src = ?)` SQL 片段。
- `SearchQuery.bank_filter: Option<String>` vs `BankId` newtype。
- `dump_parity.sh` 里重复的 run/capture/fail 块。
- `parity_check.py` 的 3 个 mode 分支 vs `gate_passes()`。
- `explain()` 的 9 个位置参数。
- 新增 Python 里 >50 行的函数。

## 4. 顺手发现、但**不在**本轮范围内(只报不改)

- `crates/exam-engine/examples/smoke_realdata.rs:24` 还有一个硬编码的开发者路径兜底 —— 与 A7 同一类,但不在本轮清单里。
- `scripts/dump_parity.sh:34` 的 `PY_ROOT` 默认值也是硬编码开发者路径(命令行可覆盖,故未动)。
