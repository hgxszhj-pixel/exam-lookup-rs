# R-033 — 检索分词的两个缺陷(`stem_of` 不幂等 / CJK+ASCII 混排召回异常)

**轮次**:2026-11-20 通读全项目轮(T11 的副产品)
**集成分支**:`audit-2026-11-20`
**状态**:⏸ **未修** —— 两项都触及「Rust 侧与 Python 侧的跨语言契约」,属用户决策

## 1. `stem_of` 不幂等

**位置**:`crates/exam-engine/src/parse.rs::stem_of`

**现象**:`stem_of(stem_of(s)) != stem_of(s)`。它忠实复刻了 Python 端
`exam-lookup/solve.py::stem_of` 的分支逻辑 ——「先切空括号;若这一刀没切掉实质内容,
再切选项前缀」—— 所以第二次作用在已经切过的文本上会得到不同结果。

**为什么不是 bug**:`nqstem` 是**建库时一次性算好写进列里**的,不存在「对已切结果再切一次」
的路径。幂等性在这里不是契约。

**为什么还是记下来**:property 测试无法为它写断言(除非断言「不幂等」,那等于把实现细节钉死)。
更重要的是:**改它就改了跨语言契约** —— Python 端同一函数的行为一变,Rust 侧不同步,
parity 门禁会红,而「Python 侧要不要一起改」不是本仓库单方面能定的。

**若要修**:两侧同步改 `stem_of` 的分支语义,并把 parity 门禁的 stem 维度纳入断言。

## 2. CJK + ASCII 混排查询:命中了,但分数≈0 且排在无关结果之后

**位置**:索引侧 `crates/exam-engine/src/parse.rs::cjk_expand` · 查询侧
`crates/exam-engine/src/search.rs::build_fts_term`

**机制**:索引侧 `cjk_expand` **只在相邻两个 CJK 之间插空格**,于是
「中文abc是啥」被索引成 `中 文abc 是 啥` —— unicode61 会把 `文abc` 粘成**一个** token。
查询侧 `build_fts_term` 却把 CJK 与 ASCII **拆开**成两个 token。两侧分词不一致,
于是「中文abc」这个查询**匹配不到**索引里的 `文abc`。

**实测**(本轮用真 CLI 复现,语料是三道题的临时 bank):

```
$ exam-cli search --db q.db "中文abc" --json
[
  { "id": "Q-CJK",       "question": "纯中文题目",   "score": -0.4446764134941358, "match_kind": "fts" },
  { "id": "Q-CJK-ASCII", "question": "中文abc是啥", "score": -1.080357142857143e-6, "match_kind": "fts" }
]
```

**对照**:纯中文查询命中正常(`-0.889`),纯 ASCII 查询命中正常(`-1.104`),
只有 **CJK+ASCII 混排**这一类异常:

- 真正该命中的 `Q-CJK-ASCII` **分数 ≈ 0**(`-1.08e-6`,几乎等于没匹配上),
  被排在**无关**的 `Q-CJK` 后面;
- 用户搜「中文abc」,看到的第一条是**不含「abc」的题**。

**为什么没修**:修法有两条路,都要动跨语言契约 ——
(a) 索引侧也把 CJK 与 ASCII 分开(`cjk_expand` 在 CJK↔ASCII 边界也插空格);
(b) 查询侧不拆,跟索引侧保持一致。
(a) 会改变索引内容 ⇒ 必须重建全部索引,且要让 Python 端同步;
(b) 会让纯 ASCII 查询的召回变差。哪条对,是产品决策。

**建议的下一步**:把它接进 T9 的召回差分基线(那正是「Rust 与 Python 召回差异」的度量),
先量出影响面(真实 1768 题语料里有多少题含 CJK+ASCII 混排),再决定改哪一侧。

## 3. 复现方式

```bash
# 造一个三道题的语料(banks/t.json):一题 CJK+ASCII 混排、一题纯中文、一题纯 ASCII
exam-cli --data-root <root> index --out <root>/q.db --rebuild
exam-cli search --db <root>/q.db "中文abc" --json   # 混排查询 → 排序异常
exam-cli search --db <root>/q.db "纯中文" --json     # 对照 → 正常
exam-cli search --db <root>/q.db "pure ascii" --json # 对照 → 正常
```
