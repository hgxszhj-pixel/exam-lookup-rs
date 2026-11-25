# R-058 — `scripts/parity_check.py` 拆成模块(纯搬移,行为逐字节不变)

**轮次**:2026-11-25(ticket U3a)
**集成分支**:`feat/u3a-parity-check-split`(从 `audit-2026-11-24` @ `bd1e0d2` 拉出)
**改动文件**:`scripts/parity_check.py`(改写)、`scripts/parity_norm.py`(新增)、
`scripts/parity_compare.py`(新增)、`scripts/parity_fixtures.py`(新增)、
`docs/reports/R-058-parity-check-split.md`(本文件)

---

## 1. 为什么拆

仓库自己定的上限是「文件 < 800 行」(`common/coding-style.md`:
*MANY SMALL FILES > FEW LARGE FILES,200-400 行典型,800 max*)。
`scripts/parity_check.py` 是 **1366 行** —— 超了 566 行。
2026-11-20 审计 §5.2b 第 17 条把它记成一条标准违背,2026-11-24 那一轮只做了
「判红规则一份化」(R-055),拆分留到了本轮。

**本轮是纯搬移**:不改任何判红规则、不改任何输出文字、不改任何阈值、
不删任何函数、不丢任何函数体。

## 2. 行数:改前 / 改后

| 文件 | 改前 | 改后 | 变化 |
|---|---:|---:|---|
| `scripts/parity_check.py` | 1366 | **467** | −899 |
| `scripts/parity_norm.py` | —(不存在) | 278 | 新增 |
| `scripts/parity_compare.py` | —(不存在) | 496 | 新增 |
| `scripts/parity_fixtures.py` | —(不存在) | 233 | 新增 |
| `scripts/parity_gate.py` | 97 | 97 | **没动**(R-055 的判红唯一实现) |
| `scripts/recall_diff.py` | 1241 | 1241 | 没动(**不在本 ticket 范围**,见 §6) |

拆完后 `scripts/` 下每个文件都 < 800 行。

## 3. 新模块的职责(每个一句话)

| 文件 | 职责 |
|---|---|
| `scripts/parity_norm.py` | 常量(参与比较的字段集 / 类型别名 / 样本条数上限)+ 归一化:把两侧 dump 各自的形状统一成「可比较的 dict」(区分「键不存在」与「存在但为空」)。 |
| `scripts/parity_compare.py` | 比较核心:按 id 配对 + 逐字段比对 + 顺序单独核对,产出三种模式的差异统计与样本(`compare` / `compare_cards` / `compare_answers`)。 |
| `scripts/parity_fixtures.py` | 门禁自测用的合成样本与变异装置:两侧 dump 合成器、字段/顺序/meta 变异器,以及一组「旧实现全都判绿」的必红用例。 |
| `scripts/parity_check.py` | **CLI 入口**:argparse、`main()` 的三种模式输出、`--self-test` 门禁自测。 |

### 为什么自测留在 `parity_check.py` 而不是拆走

`_run_cli()` 用 `os.path.abspath(__file__)` **重新 fork 本脚本**来拿真实退出码:

```python
subprocess.run([sys.executable, os.path.abspath(__file__), py_path, ru_path, ...])
```

`__file__` 一旦变成 `parity_selftest.py`,自测就会去跑**另一个脚本** ——
「门禁能变红」这个断言会悄悄测错对象。所以 `_run_cli` / `self_test` 必须
和入口脚本同文件。这是本轮拆分里唯一一处**不能**按「职责」拆的地方,已在
`parity_check.py` 的模块文档里写明原因。

## 4. 判红规则仍然只有一份(R-055 的成果没被拆散)

```
$ grep -rn "def gate_reasons" scripts/
scripts/parity_gate.py:52:def gate_reasons(res, threshold, mode="questions") -> List[str]:
  -> 实现数: 1

$ git diff --stat HEAD -- scripts/parity_gate.py
  (空 = 未改动)
```

`parity_gate.py` 本轮**一个字节都没动**。三条判红路径仍然全部委托给它:

| 路径 | 调用 |
|---|---|
| `--self-test` | `_gate_passes_impl(res, threshold, "questions")` |
| CLI `questions` | `_gate_reasons(res, args.threshold, "questions")` |
| CLI `cards` | `_gate_reasons(res, args.threshold, "cards")` |
| CLI `answers` | `_gate_reasons(res, args.threshold, "answers")` |

## 5. 证据:「行为逐字节不变」+「门禁仍然能变红」

### 5.1 怎么保证函数体没丢

拆分不是手抄,是**按 AST 行号切片**:先用 `ast.parse` 拿到每个顶层
`def` / `class` / 常量赋值的精确 `lineno..end_lineno`,再按行号切片搬运。
搬运后跑一条完整性检查 —— 原文件里 **46 个顶层项的函数体**,必须在
新文件里**逐字节出现且各出现一次**:

```
=== body integrity ===
  46/46 bodies relocated byte-identically, exactly once each
```

原文件的 47 行注释里,46 行原样搬过去(第 47 行是
`# 同目录模块(parity_gate)要先能 import ...`,措辞随新模块列表微调)。

### 5.2 `--self-test`:改前 / 改后逐字节一致

```
$ python3 scripts/parity_check.py --self-test > /tmp/u3a_selftest_before.txt 2>&1; echo "rc=$?"
rc=0
# ...(改完后)
$ python3 scripts/parity_check.py --self-test > /tmp/u3a_selftest_after.txt 2>&1; echo "rc=$?"
rc=0
$ diff /tmp/u3a_selftest_before.txt /tmp/u3a_selftest_after.txt
[ok] Files are identical        # diff 无输出
```

`md5` 也对上了:

```
$ md5 -q /tmp/u3a_selftest_before.txt /tmp/u3a_selftest_after.txt
efa53d7527a20a6c828b363a4b051deb
efa53d7527a20a6c828b363a4b051deb
```

自测输出全文(22 行,改前改后完全相同):

```
[self-test] 一致样本: 0/100 → 判绿 ✓
[self-test] 变异 0.5%: 1/100 = 1.00% → 检测到差异 ✓
[self-test] 变异 2.0%: 2/100 = 2.00% → 检测到差异 ✓
[self-test] 变异 50.0%: 50/100 = 50.00% → 检测到差异 ✓
[self-test] 变异 2.0% → 判定为红 ✓
[self-test] 变异 50.0% → 判定为红 ✓
[self-test] 单侧全缺: 100/100 = 100.00% → 判红 ✓
[self-test] 双侧皆空:分母 0 → 判红 ✓
[self-test] 一致样本 CLI: rc=0 = 0 ✓
[self-test] 变异「两侧同一字段同时变空(空值拼写不同)」: 字段不一致 1/100 → CLI rc=1 ≠ 0 ✓  (❌ parity FAIL:题目差异率 1.00% > 阈值 0.00%)
[self-test] 变异「一侧字段缺失 vs 另一侧空值」: 字段不一致 1/100 → CLI rc=1 ≠ 0 ✓  (❌ parity FAIL:题目差异率 1.00% > 阈值 0.00%)
[self-test] 变异「同一 bank 内两题对调」: 顺序不一致 2 处 → CLI rc=1 ≠ 0 ✓  (❌ parity FAIL:2 处题目顺序不一致)
[self-test] 变异「bank meta 漂移」: meta 不一致 1 个 bank → CLI rc=1 ≠ 0 ✓  (❌ parity FAIL:1 个 bank 的 meta 不一致)
[self-test] 变异「_meta.total_questions 不一致」: total_questions 不一致 → CLI rc=1 ≠ 0 ✓  (❌ parity FAIL:_meta.total_questions 不一致(python=100, rust=99); rust 侧 _meta.total_questions=99 与实际题数 100 不符)
[self-test] 配对降级(mixed)的一致样本 CLI: rc=0 = 0 ✓
[self-test] 变异「配对降级(mixed)+两题对调」: 顺序不一致 2 处 → CLI rc=1 ≠ 0 ✓
[self-test] 顺序维度不可测: 汇总行打印「未检查(配对降级)」→ 判红 ✓
[self-test] cards 一致样本: CLI rc=0 = 0 ✓  (✅ parity OK)
[self-test] cards 改坏一张卡片的 title: CLI rc=1 ≠ 0 ✓  (❌ parity FAIL:卡片差异率 2.50% > 阈值 0.00%)
[self-test] answers 一致样本: CLI rc=0 = 0 ✓  (✅ parity OK)
[self-test] answers 改坏一道题的合并答案: CLI rc=1 ≠ 0 ✓  (❌ parity FAIL:合并答案差异率 5.00% > 阈值 0.00%)
[self-test] OK — 门禁能区分一致(绿) / 有差异(红)
```

**这就是「能让它红」的证据**:自测里 5 个 CLI 级变异用例全部 `CLI rc=1 ≠ 0`
——门禁不是「看起来在工作」,是**实跑确认过 rc≠0**。

### 5.3 真实语料:三种模式改前改后逐字节一致

真实语料来自 `/Users/hgxszhj/x_videos-dowloads/exam-lookup/`(**只读**):
Python 侧 `scripts/dump_banks.py` / `scripts/dump_cards.py`,
Rust 侧 `/usr/local/bin/cargo run --bin exam-cli -- --data-root ... dump`。

| 模式 | 语料 | 改前 rc | 改后 rc | `diff` |
|---|---|---:|---:|---|
| `questions` | 1768 题 / 17 bank | 0 | 0 | **无输出** |
| `cards` | 1278 张卡片 | 0 | 0 | **无输出** |
| `answers` | 193 道合并答案 | 0 | 0 | **无输出** |

```
$ diff /tmp/u3a_q_before.txt /tmp/u3a_q_after.txt   # questions
$ diff /tmp/u3a_c_before.txt /tmp/u3a_c_after.txt   # cards
$ diff /tmp/u3a_a_before.txt /tmp/u3a_a_after.txt   # answers
(三条都无输出)
```

### 5.4 真实语料上「门禁能变红」:5 个变异用例,改前改后一致

光「都是绿的」证明不了门禁有牙 —— 所以在**真实 dump** 上造了 5 种变异,
把**改前的脚本**(从 `git show HEAD:scripts/parity_check.py` 还原到
`/tmp/u3a_orig/`)与**改后的脚本**并排跑,输出与退出码都相同:

| 变异 | 改前 | 改后 | 判红理由 |
|---|---|---|---|
| 一道题的 `analysis` 改坏 | rc=1 | rc=1 | 题目差异率 0.06% > 阈值 0.00% |
| 同一 bank 内两题对调 | rc=1 | rc=1 | 2 处题目顺序不一致 |
| bank `meta.title` 漂移 | rc=1 | rc=1 | 1 个 bank 的 meta 不一致 |
| `_meta.total_questions` 改成 99 | rc=1 | rc=1 | `_meta.total_questions` 不一致(且与实际题数不符) |
| 删掉一整个 bank | rc=1 | rc=1 | 题目差异率 2.66% > 阈值 0.00% + total_questions 与实际题数不符 |

### 5.5 错误路径 / 边界路径:改前改后一致

| 用例 | 改前 = 改后? |
|---|---|
| 无参数(usage 错误) | ✓ IDENTICAL |
| 只给一个 dump 路径 | ✓ IDENTICAL |
| dump 文件不存在 | ✓ IDENTICAL |
| dump 不是合法 JSON | ✓ IDENTICAL |
| `--mode nope`(非法 mode) | ✓ IDENTICAL |
| `--threshold 0.5`(浮点阈值) | ✓ IDENTICAL |

### 5.6 端到端:仓库自己的编排脚本

```
$ bash scripts/dump_parity.sh /Users/hgxszhj/x_videos-dowloads/exam-lookup /tmp/u3a_e2e
[1/6] 门禁自测(必须能变红)...        ✓
[2/6] Python dump ...                ✓ 1768 题 / 1278 卡片 / 193 合并答案
[3/6] Rust dump ...                  ✓ 1768 题 / 1278 卡片
[4/6] 题目级比较 ...                  ✓ 0 / 1768 题不一致 (0.00%)
[5/6] 卡片级比较(T7)...               ✓ 0 / 1278 张卡片不一致 (0.00%)
[6/6] 合并答案比较(T8)...             ✓ 0 / 193 题答案不一致 (0.00%)
✅ parity 流程全部通过
rc=0
```

### 5.7 调用方式不变(不依赖 cwd)

```
$ cd / && python3 <repo>/scripts/parity_check.py --self-test     # ✓
$ cd /tmp && python3 <repo>/scripts/parity_check.py --self-test  # ✓
$ cd <repo> && python3 scripts/parity_check.py --self-test       # ✓
```

同目录模块的 import 走**各模块自己的一行**
`sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))` ——
与 R-055 引入 `parity_gate` 时的做法一致,`scripts/` 目录下**没有**
`__init__.py`(现状保持不变,没擅自加)。

## 6. 做了什么 / 没做什么

### 做了什么

- 把 `scripts/parity_check.py` 1366 行拆成 4 个文件(入口 + 3 个模块),
  每个都 < 800 行(最大 496)。
- 拆分方式是**按 AST 行号切片搬运**,46 个顶层项的函数体逐字节不变
  (§5.1 的完整性检查)。
- 判红规则的唯一实现(`scripts/parity_gate.py`)保持**一份**,本轮零改动。
- 保持 CLI 契约不变:`python3 scripts/parity_check.py <py> <rust> [--mode ...]`
  与 `python3 scripts/parity_check.py --self-test` 照原样可用,退出码语义不变
  (0 通过 / 1 判红 / 2 用法或 IO 错误)。
- 保持 `parity_check` 的公开 API 可用(`compare` / `compare_cards` /
  `compare_answers` / `gate_passes` / `main` / `self_test` 仍能
  `from parity_check import ...`)—— 虽然仓库里目前没有别的脚本 import 它。
- 写了本报告。

### 没做(明确留给下轮 / 别的 ticket)

- **`scripts/recall_diff.py` 仍是 1241 行** —— 不在本 ticket(U3a 只点名
  `parity_check.py`)的范围。它的超长函数(`run_one_corpus` ~190 行 /
  `render_markdown` ~158 行 / `main` ~160 行)与 `explain()` 的 9 个位置参数
  (含 4 个成群出现的裸 bool)都**原样保留**,没顺手改。
- **没有新增 Python 测试**。本仓库没有 Python 测试目录,`scripts/` 下的
  Python 脚本靠 `--self-test` + `dump_parity.sh` 兜底 —— 本轮沿用同一套
  验收方式,没有另起炉灶造一个 pytest 目录(那会超出「纯重构」的范围)。
- **没有改 `docs/plans/2026-11-24-full-project-audit.md` 里的 U3 台账行**
  —— 那张表由汇总轮统一更新,本分支只产出报告。
- **没有 push**。

## 7. 说明 / 踩坑

- **上一轮草稿丢函数体的坑,这次是靠工具绕开的**:手抄函数体必然可能抄漏,
  所以改成「`ast` 取行号 → 按行切片 → 拼装 → 完整性检查(每个函数体必须
  在新文件里出现且只出现一次)」。这个检查在**每次搬完一个模块后立刻跑**,
  不攒到最后。
- **`__file__` 是这次拆分真正的约束**(见 §3):自测靠 `__file__` 重新 fork
  入口脚本拿真实退出码,所以自测不能拆走。将来谁想再拆 `self_test`,
  得先解决「怎么在不改变 `__file__` 语义的前提下 fork 入口脚本」。
- **模块顺序**按「归一化 → 比较 → 样本 → 入口」分层,依赖方向单向
  (`parity_check` → `parity_fixtures`/`parity_compare`/`parity_norm` →
  `parity_gate`),没有环。
