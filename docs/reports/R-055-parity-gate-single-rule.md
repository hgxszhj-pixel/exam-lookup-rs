# R-055 — parity 门禁的判红规则收成**一份**

**轮次**:2026-11-24 通读全项目轮(U3,部分完成)
**集成分支**:`audit-2026-11-24`
**改动文件**:`scripts/parity_gate.py`(新增)、`scripts/parity_check.py`

---

## 1. 改之前:判红规则有**两份**实现

2026-11-20 审计 §5.2b 第 20 条:

> `parity_check.py` 的「判红」规则有**两份**:`gate_passes()`(只被 `--self-test` 用)
> 与 `main()` 里三个 mode 分支各自重写的判定。**本轮已逐条核对:两者今天等价** ——
> questions 模式的 CLI 路径六项全查(total==0 / pct>阈值 / order_mismatched /
> meta_mismatched / total_questions_problems / order_checked==0),cards 与 answers 模式
> 各查 total==0 / pct>阈值 / structural,`structural` 也确实进了 `reasons` 而不只是打印。
> **风险是将来漂移**,不是现在有 bug。要不要合并成一份?

也就是说:**今天不是 bug,是下一次改动就会踩的雷** —— 有人给 `gate_passes()` 加一个条件,
忘了同步 `main()` 里的三个分支,自测还绿着,门禁却放行了。

## 2. 改之后

新增 `scripts/parity_gate.py` —— **判红规则的唯一实现**:

```python
def gate_reasons(res, threshold, mode="questions") -> List[str]:
    """判红规则 —— **唯一实现**。返回判红理由列表;空列表 = 绿。"""
```

`parity_check.py` 的**三条路径**现在都调它:

| 路径 | 之前 | 现在 |
|---|---|---|
| `--self-test` | 本地 `gate_passes()` | `_gate_passes_impl(res, threshold, "questions")` |
| CLI `questions` 分支 | 自己重写的 6 个条件 | `_gate_reasons(res, threshold, "questions")` |
| CLI `cards` 分支 | 自己重写的 3 个条件 | `_gate_reasons(res, threshold, "cards")` |
| CLI `answers` 分支 | 自己重写的 3 个条件 | `_gate_reasons(res, args.threshold, "answers")` |

**判红条件**(对所有 mode 相同,只有文案按 mode 不同 —— 文案在 `MODE_RULES` 里):

1. 分母为 0 —— 没有可比较的对象,门禁无法判定(空门禁自暴);
2. 差异率超阈值;
3. 题目顺序不一致(只有 questions);
4. bank meta 漂移(只有 questions);
5. `_meta.total_questions` 不一致 / 与实际题数不符(只有 questions);
6. 顺序维度一个 bank 都没核对过 ⇒ **不可测** ⇒ 判红(C-04);
7. 结构性差异(`structural`:cards / answers 的 `_meta.total_cards` 等)。

**两个容易踩的坑,实现里都处理了**:

- 第 3/4/5 条用 `.get()` 读 —— cards / answers 的结果 dict 里**没有**这些键,
  取不到就是「该维度不存在」⇒ 不判红。
- 第 6 条**必须显式判断键是否存在** —— cards / answers 的结果 dict 里没有
  `order_checked` 这个键,`res.get("order_checked", 0) == 0` 会**恒真**
  ⇒ 把 cards / answers 全部误判成红。

## 3. 怎么证明「判红判定没变」

**动手前逐条对过**旧实现与新实现的条件、顺序、文案:

| | 旧(questions) | 新 | 一致? |
|---|---|---|---|
| 1 | `res["total"] == 0` | 同 | ✓ |
| 2 | `res["pct"] > threshold` | 同 | ✓ |
| 3 | `res["order_mismatched"] > 0` | `res.get(..., 0) > 0` | ✓ |
| 4 | `res["meta_mismatched"] > 0` | `res.get(..., 0) > 0` | ✓ |
| 5 | `if tq_problems: reasons.extend(...)` | `res.get("total_questions_problems", [])` | ✓(`out["total_questions_problems"] = tq_problems`) |
| 6 | `res["order_checked"] == 0` | `"order_checked" in res and res["order_checked"] == 0` | ✓(questions 恒有该键;cards/answers 没有 ⇒ 旧实现也不会走到这条) |
| 7 | cards/answers 才 extend `res["structural"]` | `res.get("structural", [])` | ✓(questions 的结果 dict **没有** `structural` 键) |

**实测**(真实语料,1768 题 / 1278 卡片 / 193 合并答案):

```
$ python3 scripts/parity_check.py --self-test
改前 rc=0 / 改后 rc=0 —— 输出逐字节一致
  (5 个变异用例全部判红:字段同时变空 / 一侧缺失 vs 另一侧空 / 两题对调 /
   bank meta 漂移 / total_questions 不一致)

$ bash scripts/dump_parity.sh <corpus> <tmp>
改前 rc=0 / 改后 rc=0 —— 输出逐字节一致
  (题目级 + 卡片级 + 合并答案 + 门禁自测,六项全过)
```

## 4. 本轮**没做**的(原 U3 范围,留给下轮)

U3 的完整范围是把两个脚本都拆到仓库自己的 800 行上限以下。配额耗尽前只完成了
「判红规则一份化」这一项,其余**未做**:

- `scripts/parity_check.py` 仍是 **1398 行**(目标 < 800):
  比较层(`_norm_*` / `compare*`)约 727 行可抽成 `parity_compare.py`,
  自测层约 220 行可抽成 `parity_selftest.py` —— 两个模块的**草稿已写好**
  (`parity_compare.py` 完整;`parity_selftest.py` 的函数体在抽取过程中丢了,
  **不可用**,需重写)。本轮**没有**动它们,避免在配额耗尽的收尾阶段改一个门禁脚本。
- `scripts/recall_diff.py` 仍是 **1241 行**,`explain()` 仍收 9 个位置参数
  (其中 4 个裸 bool 成群出现,`like_expected` 与 `like_py_key` 近似同义词,
  **传反了会静默污染结论**)。
- `run_one_corpus`(~190 行)/ `render_markdown`(~158 行)/ `main`(~160 行)/ `self_test`(~220 行)
  四个超长函数未拆。

这些属于**维护性**而非正确性问题,按风险排在「留给用户审核」一档。

## 5. 说明

- 判红**条件**对三个 mode 完全相同,只有**文案**不同 —— 这是刻意的:
  条件一份化才叫「只有一份实现」,文案分开只是措辞。
- `parity_gate.py` 不依赖 `parity_check.py` 的任何东西,也不反过来依赖 ——
  它是独立的纯函数模块,可以单独测。
