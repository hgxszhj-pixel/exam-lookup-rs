# R-059 —— `scripts/recall_diff.py` 拆模块 + `explain()` 具名化

> 对应工单:**U3b**(2026-11-24 全项目审计 §U3「Python 脚本卫生」的后半段)。
> 上半段是 U3a(`parity_check.py` 拆分 + 判红规则一份化,见 R-055);
> 本文件只管 `recall_diff.py`,**不碰** `scripts/parity_check.py` / `scripts/parity_gate.py`。

## 1. 为什么要做

`scripts/recall_diff.py` 是 **1241 行**,超过仓库自己定的 **800 行上限**
(`CLAUDE.md` / 全局 `common/coding-style.md`「200–400 行典型,800 max」)。
另外它有一个具体的设计缺陷(2026-11-20 审计 §21):

> `recall_diff.py` 的 `explain()` 收 **9 个位置参数**、其中几个裸 bool 总是成群出现,
> 且 `like_expected` 与 `like_py_key` 是近似同义词 —— **传反了会静默污染结论**。

裸 bool 在调用点长这样:

```python
"explanation": explain(
    category, py_key, py_score, rust_hits, expected_key,
    like_expected, like_py_key, expected_in_corpus, expected_rank,
),
```

读代码的人看到 `like_expected` / `like_py_key` / `expected_in_corpus` 三个 `True/False`
挨在一起,**看不出哪个是哪个** —— 而这三个恰好决定「这条差异算 **缺陷** 还是算
**FTS 遮蔽**」两种完全不同的归因。

## 2. 做了什么(纯重构)

### 2.1 拆成 4 个模块

| 文件 | 行数 | 职责(一句话) |
|---|---|---|
| `scripts/recall_diff.py` | **320** | **CLI 入口**:argparse 参数定义、镜像语料根的搭建、两轮编排、产物落盘、退出码。 |
| `scripts/recall_core.py` | **489** | **公共底座**:常量、文本归一(CJK/ASCII 边界)、Python 侧与 Rust 侧的索引/检索适配层、查询族派生、`solve.py::lookup` 适配层。 |
| `scripts/recall_engine.py` | **366** | **判定与解释引擎**:命中路径反推、差异分类、期望题位置分桶、逐条差异解释(`explain`)、单份 Rust 索引上的完整差分(`run_one_corpus`)。 |
| `scripts/recall_report.py` | **192** | **报告渲染**:把 summary dict 渲染成 Markdown(`pct` / `render_markdown`)。 |

**每个文件都 < 800 行** ✅(最大的 `recall_core.py` 489 行)。

拆分前 → 拆分后:

| 文件 | 拆分前 | 拆分后 |
|---|---|---|
| `scripts/recall_diff.py` | 1241 | 320 |
| `scripts/recall_core.py` | — | 489 |
| `scripts/recall_engine.py` | — | 366 |
| `scripts/recall_report.py` | — | 192 |
| 合计 | 1241 | 1367(+126 = 模块 docstring / import 样板 / 小节标题) |

**函数一件没少**:原文件 **26** 个顶层函数(含 1 个私有 `_expected_bucket`)全部保留,
每个都进了且只进了一个模块(用 AST 校验过,见 §4.1):

| 模块 | 函数数 | 函数名 |
|---|---|---|
| `recall_core.py` | 16 | `src_stem` `is_cjk` `is_ascii_alnum` `has_cjk_ascii_boundary` `cjk_runs` `cjk_expand_py` `glued_tokens` `load_solve_module` `build_python_index` `read_python_corpus` `run_rust_index` `run_rust_search` `read_rust_corpus` `rust_like_match` `derive_queries` `py_lookup` |
| `recall_engine.py` | 5(+1 个 `ExplainInput` 类) | `rust_path_of` `classify` `_expected_bucket` `explain` `run_one_corpus` |
| `recall_report.py` | 2 | `pct` `render_markdown` |
| `recall_diff.py` | 3 | `stage_mirror_root` `default_data_root` `main` |

### 2.2 `explain()` 改成具名结构

新签名:`explain(inp: ExplainInput) -> str`,`ExplainInput` 是 `@dataclass(frozen=True)`。

改造前 `explain()` 的签名(**9 个位置参数**,其中 1 个带默认值):

```python
def explain(
    category: str,
    py_key: Optional[Tuple[str, str]],
    py_score: float,
    rust_hits: List[Dict[str, Any]],
    expected_key: List[str],
    like_expected: bool,
    like_py_key: bool,
    expected_in_corpus: bool,
    expected_rank: Optional[int] = None,
) -> str:
```

> 工单原文写的是「9 个位置参数 + **4 个**裸 bool」。实测签名里 `bool` 标注的
> 是 **3 个**(`like_expected` / `like_py_key` / `expected_in_corpus`);第 4 个
> 「裸开关」是 `expected_rank: Optional[int] = None` —— 它同样看不出是「名次」
> 还是「标志」。三个真 bool 本轮全部自解释化;`expected_rank` 也一并搬进了
> 具名结构(字段名 `expected_rank` 与原参数名一致,零歧义)。

**字段顺序与改造前的位置参数顺序完全一致**,所以语义天然等价;调用点一律用
**关键字实参**,顺序传错在语法层面就不可能发生。

#### 参数对照表(逐个)

| # | 改造前:位置参数(名 / 类型) | 改造后:`ExplainInput` 字段(名 / 类型) | 调用点的值 | 语义 |
|---|---|---|---|---|
| 1 | `category: str` | `category: str` | `category` | 差异分类(`classify()` 的返回值) |
| 2 | `py_key: Optional[Tuple[str, str]]` | `python_key: Optional[Tuple[str, str]]` | `py_key` | Python 侧命中的跨侧主键;`None` = Python 没命中 |
| 3 | `py_score: float` | `python_score: float` | `py_score` | Python 侧 SequenceMatcher 比值 |
| 4 | `rust_hits: List[Dict[str, Any]]` | `rust_hits: List[Dict[str, Any]]` | `rust_hits` | Rust 侧命中列表 |
| 5 | `expected_key: List[str]` | `expected_key: List[str]` | `expected_key` | 期望题的跨侧主键 |
| 6 | `like_expected: bool` | **`like_would_match_expected: bool`** | `like_expected` | LIKE 兜底本该命中**期望题**吗 |
| 7 | `like_py_key: bool` | **`like_would_match_python_hit: bool`** | `like_py_key` | LIKE 兜底本该命中**Python 命中的那道题**吗 |
| 8 | `expected_in_corpus: bool` | **`expected_in_rust_corpus: bool`** | `expected_in_corpus` | 期望题在 Rust 索引语料里吗 |
| 9 | `expected_rank: Optional[int] = None` | `expected_rank: Optional[int] = None` | `expected_rank` | 期望题在 Rust top-N 里的名次 |

**三个裸 bool 全部有了自解释的名字**,而且新名字**逐字取自产物 JSON 里的同名字段**
(`like_would_match_expected` / `like_would_match_python_hit` / `expected_in_rust_corpus`
都是 `recall_diff.json` 里 `runs.*.records[*]` 的键)——
这样「字段 ↔ JSON 键」一一对应,读代码时不用再在脑子里翻译一次。

#### 怎么核对顺序的 —— 三道独立验证

**① 逐参数 diff(肉眼可查)。** `run_one_corpus` 里 `explain(...)` 调用点的 diff
**只有这一处**,前后各行的 JSON 键(`"like_would_match_python_hit": like_py_key` 等)
**一个字都没动**:

```diff
             "explanation": explain(
-                category,
-                py_key,
-                py_score,
-                rust_hits,
-                expected_key,
-                like_expected,
-                like_py_key,
-                expected_in_corpus,
-                expected_rank,
+                ExplainInput(
+                    category=category,
+                    python_key=py_key,
+                    python_score=py_score,
+                    rust_hits=rust_hits,
+                    expected_key=expected_key,
+                    like_would_match_expected=like_expected,
+                    like_would_match_python_hit=like_py_key,
+                    expected_in_rust_corpus=expected_in_corpus,
+                    expected_rank=expected_rank,
+                )
             ),
```

**② 差分测试(可执行,不是靠眼看)。** 把**改造前的原始单文件**当模块 import 进来,
对参数空间做**全笛卡尔积**逐点比较 `orig.explain(*positional)` 与
`new.explain(ExplainInput(**kwargs))`:

```
比较了 9216 组参数组合,不一致 0 组
RESULT: PASS —— explain() 具名化后语义逐条不变
```

(笛卡尔积 = 6 个分类 × 2 种 `py_key` × 4 种 score × 3 种 `rust_hits` ×
2 种 `expected_key` × 2³ 种 bool × 4 种 rank = 9216 组。)

**③ 变异测试 —— 证明上面那个差分测试不是「永远绿」。**
故意把两个最容易传反的 bool **对调**
(`like_would_match_expected=like_py_key` / `like_would_match_python_hit=like_expected`),
差分测试立刻红:

```
mutant 不一致组数: 128 -> PASS(测试能变红)
```

## 3. 没改的东西(硬约束逐条)

| 约束 | 落实情况 |
|---|---|
| 不许改判红规则 | 判红相关代码(`classify` / `_expected_bucket` / `gate`-类判定)**逐 AST 未变**;缺陷判定的三个条件 `(a)(b)(c)` 一个字没动 |
| 不许改输出文字 | `explain()` 的 5 段文案、`render_markdown()` 的全部文案、`CATEGORY_LABEL` 逐字未变(§4.1 逐 AST 校验 + §4.3 产物逐字节比对) |
| 不许改阈值 | `PY_FLOOR=0.72` / `PY_KEEP=60` / `RUST_STEM_EXACT_SCORE=1.0` / `RUST_LIKE_SCORE=-1000.0` 值一致(逐 AST 校验) |
| 不许改默认参数值 | `argparse` 的 8 个 `add_argument` 的 `default=` 一个没动;`--seed 20261120` / `--limit 16` / `--runs mirror,full` 原样 |
| 不许删函数、不许丢函数体 | 28 个函数全部保留,**逐 AST `ast.dump` 比对完全一致**(§4.1) |
| `explain()` 调用点语义一模一样 | 9216 组参数组合差分测试全等 + 变异测试能变红(§2.2) |
| 模块 import 不依赖 cwd | 沿用仓库现有约定(`scripts/parity_check.py` 已经在用):`sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))` + `from <同目录模块> import ...  # noqa: E402`。**没有**加 `scripts/__init__.py`(仓库现状就没有) |
| 不许碰 `parity_check.py` / `parity_gate.py` | 本次 diff 只含 `scripts/recall_*.py` 与本文件 |

### 目录结构的取舍

`scripts/` 现状:**没有** `__init__.py`(`dump_banks.py` / `dump_cards.py` /
`parity_check.py` / `parity_gate.py` / `recall_diff.py` 都是平铺的独立脚本)。
本仓库已有的**唯一**一处「同目录模块互相 import」是 `scripts/parity_check.py` →
`scripts/parity_gate.py`,用的就是上面那条 `sys.path.insert` + 平铺 import 的写法。
本轮**照抄现有约定**,没有擅自把 `scripts/` 变成 package(那会要求改
`parity_check.py` 的 import 方式,而那个文件正由别的 agent 改)。

验证过的调用形态:

| 调用形态 | 改造前 | 改造后 |
|---|---|---|
| `cd <repo> && python3 scripts/recall_diff.py --help` | ✅ | ✅(逐字节一致) |
| `python3 <abs>/scripts/recall_diff.py --help`(任意 cwd) | ✅ | ✅ |
| `cd / && python3 <abs>/scripts/recall_diff.py --help` | ✅ | ✅ |
| `python3 -m scripts.recall_diff` | ❌ 本来就 ❌(`No module named scripts.recall_diff`) | ❌ 同上,**无回归** |

## 4. 验证(全部实跑)

### 4.1 函数体逐 AST 一致

用 `ast.parse` + `ast.dump` 比对每个函数的语法树(不是比文本 —— 文本比不了上下文):

```
== _expected_bucket       AST 完全一致
== build_python_index     AST 完全一致
== cjk_expand_py          AST 完全一致
== cjk_runs               AST 完全一致
== classify               AST 完全一致
== default_data_root      AST 完全一致
== derive_queries         AST 完全一致
== explain                AST 有变化(预期内 —— 本次工单就是改它)
== glued_tokens           AST 完全一致
== has_cjk_ascii_boundary AST 完全一致
== is_ascii_alnum         AST 完全一致
== is_cjk                 AST 完全一致
== load_solve_module      AST 完全一致
== main                   AST 完全一致
== pct                    AST 完全一致
== py_lookup              AST 完全一致
== read_python_corpus     AST 完全一致
== read_rust_corpus       AST 完全一致
== render_markdown        AST 完全一致
== run_one_corpus         AST 有变化(预期内 —— 只改了 explain 的调用点)
== run_rust_index         AST 完全一致
== run_rust_search        AST 完全一致
== rust_like_match        AST 完全一致
== rust_path_of           AST 完全一致
== src_stem               AST 完全一致
== stage_mirror_root      AST 完全一致
== const CATEGORIES         值一致
== const CATEGORY_LABEL     值一致
== const FAMILIES           值一致
== const MIXED_FAMILIES     值一致
== const PY_FLOOR           值一致
== const PY_KEEP            值一致
== const RUST_LIKE_SCORE    值一致
== const RUST_STEM_EXACT_SCORE 值一致

RESULT: PASS —— 所有函数体与常量逐 AST 一致
```

`run_one_corpus` 的 diff 只有 29 行(含 3 行 diff 头 ⇒ 实际**删 9 行 / 加 11 行**,
就是 §2.2 那段调用点),该函数其余 180 行逐字未动。

### 4.2 `--help` 逐字节一致

```bash
$ python3 scripts/recall_diff.py --help > /tmp/u3b_help_after.txt 2>&1
$ diff /tmp/u3b_help_before.txt /tmp/u3b_help_after.txt
(无输出)
```

### 4.3 真实运行逐字节一致

```bash
# Rust 侧先 build 出来(必须用绝对路径 /usr/local/bin/cargo —— 本机 shell hook 会改写 cargo)
/usr/local/bin/cargo build --workspace --bin exam-cli

# 改前(原始单文件)与改后(4 个模块)用**完全相同**的参数各跑一次
python3 /tmp/u3b_orig/recall_diff.py --data-root <exam-lookup-root> \
        --rust-cli <wt>/target/debug/exam-cli --out-dir /tmp/u3b_run_out
python3 scripts/recall_diff.py        --data-root <exam-lookup-root> \
        --rust-cli <wt>/target/debug/exam-cli --out-dir /tmp/u3b_run_out
```

跑的是默认 `--runs mirror,full` / `--seed 20261120` / `--limit 16` / 每族 120 条
⇒ **960 条查询 × 2 轮**。结果:

```
=== BEFORE(原始单文件,1241 行)===
  rc=0
=== AFTER(拆成 4 个模块)===
  rc=0
=== --help 逐字节比 ===
  --help 逐字节一致(diff 无输出)
=== 产物对比 ===
== stdout  归一化后逐字节一致 (788 字节)
== stderr  归一化后逐字节一致 (0 字节)
== recall_diff.json 归一化后**完全一致**
== runs.full 判红相关字段全一致
== runs.mirror 判红相关字段全一致
== 顶层 corpora 一致
== 顶层 corpus_delta 一致
== 顶层 params 一致
== 顶层 schema 一致
== recall_diff.md 归一化后逐字节一致 (163820 字节)

RESULT: PASS —— 改前/改后输出逐字节一致
```

**归一化了什么、为什么**(只有两处,都是环境噪声,不是行为差异):

| 归一化项 | 为什么 |
|---|---|
| `recall-diff-work-<mkdtemp 随机尾巴>` | 每次跑 `tempfile.mkdtemp()` 出来的临时工作目录名**必然**不同 |
| 生成时间戳(`generated_at` / Markdown 里的「- 生成时间:...」) | 时间戳**必然**不同 |

JSON 里另外排除了 `runs.*.rust_db`(同样是临时路径)。**其余字段全部逐字段比对**,
包括全部判红结论:

* `runs.*.categories`(6 个分类的计数)
* `runs.*.defects` / `runs.*.shadowed`(缺陷清单 / FTS 遮蔽清单 —— 逐条内容)
* `runs.*.expected_retrieval`(期望题位置分桶)
* `runs.*.mixed_window`(R-033 混排影响面)
* `runs.*.families`(按族 × 分类的交叉表)
* `runs.*.records`(每条查询的完整记录,含 `explanation` 解释文字)
* 顶层 `corpora` / `corpus_delta`(语料对齐与语料差)

跑出来的数字(改前改后**一样**):

```
[python] 索引 1573 题
[rust:mirror] 索引 1571 题
[rust:full] 索引 1768 题
[queries] 派生 960 条查询
[mirror] 960 条查询 → same_top1=359 py_in_topn=21 disjoint=12 rust_only=568 py_only=0 both_empty=0 · 缺陷 0
[full]   960 条查询 → same_top1=331 py_in_topn=32 disjoint=29 rust_only=568 py_only=0 both_empty=0 · 缺陷 0
✅ 未发现「语料里有、Rust 却零命中」的召回缺陷
```

### 4.4 静态检查:没有漏 import 的名字

拆模块最容易翻车的地方是「某个模块用了另一个模块的常量却忘了 import」。
写了个基于 `symtable` 的检查器(逐模块找「被引用但本模块没绑定」的全局名):

```
== recall_core.py       无未定义全局名
== recall_engine.py     无未定义全局名
== recall_report.py     无未定义全局名
== recall_diff.py       无未定义全局名

RESULT: PASS —— 四个模块都没有未定义的全局名
```

这个检查器**自己也验过能变红**:故意删掉 `recall_engine.py` 里 `PY_FLOOR` 的 import,
检查器立刻报 `未定义的名字: ['PY_FLOOR']` → rc=1
(在那之前,第一版拆分的真实运行就撞上了这个坑:`NameError: name 'PY_FLOOR' is not defined`,
已修 —— 记录在这里是因为它说明「静态检查 + 真跑」两道都必要)。

## 5. 做了什么 / 没做什么

### 做了

1. `scripts/recall_diff.py` 1241 行 → 拆成 **4 个文件**,最大的 489 行,全部 < 800 行上限。
2. `explain()` 的 **9 个位置参数 + 3 个裸 bool** → `ExplainInput` **具名结构**(`frozen=True` dataclass),调用点改成关键字实参。
3. 三个裸 bool 换成**自解释且与产物 JSON 键同名**的名字。
4. 沿用仓库现有的「同目录模块 + `sys.path.insert`」约定,**没有**加 `scripts/__init__.py`。
5. 写了 `docs/reports/R-059-recall-diff-split.md`(本文件)。

### 没做(明确留给别人 / 不在范围内)

| 项 | 原因 |
|---|---|
| 没改 `scripts/parity_check.py` / `scripts/parity_gate.py` | 工单明令不许碰(另一个 agent 在改那两个文件) |
| 没改 `docs/plans/2026-11-24-full-project-audit.md` 的 U3 台账行 | 那一行现在还写着「两个脚本拆到 800 行以下未做」—— U3a/U3b 都做完后该改成「已完成」,但那份台账是**多个 agent 共享**的文件,改它容易和并行的 commit 撞车。**留给主 agent 统一收口** |
| 没改 `CLAUDE.md` | `CLAUDE.md` 里提到 `scripts/recall_diff.py`,但本轮是**纯拆分**,对外的命令行接口没变(`python3 scripts/recall_diff.py ...` 照旧可用),文档不需要跟着改;且 `CLAUDE.md` 由 U6 那个 agent 在改 |
| 没给 `recall_diff.py` 加 `__main__` 之外的入口 / 没做 `python -m` 支持 | `python -m scripts.recall_diff` **改造前就不工作**(实测 `No module named scripts.recall_diff`),保持原样,不顺手扩大范围 |
| 没删 `expected_key` 这个「函数体里没被用到」的参数 | 纯重构不该顺手改语义;它在 `ExplainInput` 里保留了位置与类型(`List[str]`),调用点照原样传。删它属于**另一次**改动(会让 diff 变大、也就不再是「逐条等价」了) |
| 没动 Rust 侧任何代码 | 本工单只涉及 `scripts/**` |
| 没跑 `cargo test` / `cargo clippy` | 本轮**没改一行 Rust**;Rust 侧只 build 了 `exam-cli`(`/usr/local/bin/cargo build --workspace --bin exam-cli`,rc=0),因为 `recall_diff.py` 要调它 |

## 6. 复现方式

```bash
cd <repo-root>
/usr/local/bin/cargo build --workspace --bin exam-cli      # 绝对路径!本机 hook 会改写 cargo

# 改前基线(原始单文件)
python3 /tmp/u3b_orig/recall_diff.py --data-root <exam-lookup-root> \
        --rust-cli <repo>/target/debug/exam-cli --out-dir /tmp/u3b_run_out

# 改后
python3 scripts/recall_diff.py --data-root <exam-lookup-root> \
        --rust-cli <repo>/target/debug/exam-cli --out-dir /tmp/u3b_run_out
```

`/tmp/u3b_orig/recall_diff.py` 是从 `bd1e0d2` 取出来的原始 1241 行版本。
