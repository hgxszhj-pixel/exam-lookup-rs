# R-017: parity 门禁自举 —— 把「永远绿」的判据修到**能红**(T1)

**Ticket**:`docs/plans/2026-11-13-blind-spot-hunt.md` → T1「parity 门禁修到『能红』」
**分支**:`ticket/T1-parity-gate`(基线 `blind-spot-hunt-2026-11-13` @ `545d6cb`)
**改动文件**:`scripts/parity_check.py`、`scripts/dump_parity.sh`、本报告
**真实语料**:`/Users/hgxszhj/x_videos-dowloads/exam-lookup`(17 题库 / 1768 题 / 1278 cards)

> **一句话**:旧门禁的 `0.00%` 里有 **4 类差异它根本看不见**。改完之后,
> 同样的真实语料仍然是 `0.00%`(**真的绿**),但同一份语料上做 5 种人为破坏,
> 门禁**全部变红**(rc≠0,实测记录见下)。

---

## 1. 旧门禁的 4 个盲区(全部实测复现,不是推测)

旧脚本 = `545d6cb:scripts/parity_check.py`(298 行)。先按 TDD 造好变异 fixture,
再拿旧脚本跑一遍 —— **这就是 RED 证据**:

```
$ python3 /tmp/t1-parity/make_fixtures.py /tmp/t1-parity/fixtures
fixtures written to /tmp/t1-parity/fixtures: ['empty_both_sides', 'meta_drift',
'missing_vs_empty', 'swap_two_questions', 'total_questions'] + same

$ for c in same empty_both_sides missing_vs_empty swap_two_questions meta_drift total_questions; do
    python3 old_parity_check.py fixtures/$c.py.json fixtures/$c.ru.json --threshold 0; echo "rc=$?"
  done
case=same                rc=0  ::  题目级 parity: 0 / 100 题不一致 (0.00%,阈值 0.00%)
case=empty_both_sides    rc=0  ::  题目级 parity: 0 / 100 题不一致 (0.00%,阈值 0.00%)   ← 盲
case=missing_vs_empty    rc=0  ::  题目级 parity: 0 / 100 题不一致 (0.00%,阈值 0.00%)   ← 盲
case=swap_two_questions  rc=1  ::  ❌ parity FAIL(>0.00%)                              ← 不是盲(见 §5.1)
case=meta_drift          rc=0  ::  题目级 parity: 0 / 100 题不一致 (0.00%,阈值 0.00%)   ← 盲
case=total_questions     rc=0  ::  题目级 parity: 0 / 100 题不一致 (0.00%,阈值 0.00%)   ← 盲
```

| # | 盲区 | 旧代码位置 | 为什么会瞎 |
|---|---|---|---|
| A | 字段被清空 → 看不见 | `parity_check.py:56-87` `_norm_question` | 第 81 行 `empty = {k for k, v in norm.items() if v in (None, "", [])}` 把空字段**整个从 dict 里删掉**。两侧用**不同写法**表示「没有」(`""` vs `null` vs 键不存在)时,两边都被删 → 相等 → 绿。 |
| B | 按位置配对 → 定位不到是哪一题 | `parity_check.py:113-166` `compare()` | `for i in range(n): a = py_qs[i]; b = ru_qs[i]` —— 题目只能按第几道配对,报出来是「第 3、4 道字段不同」,不是「id=XXX 那道题不对」。 |
| C | bank `meta` 从不比 | `parity_check.py:93-111` `_collect` | `_collect` 只收 `questions`,`meta` 整个丢掉。Rust 少导 `year`/`sourceNote` → 题目逐字相同 → 依然 0.00% 绿。 |
| D | `_meta.total_questions` 从不比 | 同上 | 两侧都导出这个字段,但谁都不看它。 |

---

## 2. 改了什么

### 2.1 `_norm_question` 不再丢字段(`scripts/parity_check.py:144`)

- 新增哨兵 `ABSENT`(`parity_check.py:97`):表示「**这个键不存在**」。
- 每个字段都保留:键不存在 → `ABSENT`;存在但为空 → 保留原值(`None` / `""` / `[]`)。
- 于是三种状态两两可分:`键不存在` ≠ `null` ≠ `""`。
  → **「一侧空串、另一侧 null」「一侧有键、另一侧没键」现在都是差异。**
- `type` 字段单独归一化到 Rust 的 5 个词表(`single/multiple/judge/fill/unknown`,
  抄 `types.rs:82` 的 `from_str_loose`),两侧用同一套词表,避免「单选 vs single」假差异。
  Rust 侧 `QuestionType` 本来就没有「字段缺失」这个状态(缺/null 都落回 Unknown),故一并折成 `unknown`。

### 2.2 按 `id` 配对 + 顺序单列(`parity_check.py:239` `_pair_questions` / `:326` `_check_order`)

- 优先按**显式 id** 配对;同一 id 出现多次时按出现次序配对(真实语料里 `changqi-anquan`
  是两个题库的合集,id 在 bank 之间会重)。
- 两侧都没有 id → 回退到位置配对,并在输出里**明说**:
  `! 配对降级: <source>/<bank>: 两侧都没有 id → 按位置配对`。
- 顺序单独比(`_check_order`):按 id 配对之后「两题对调」在字段层面看不出来
  (每道题的内容还挂在自己那个 id 上),但对试卷来说顺序就是题号 → 单列为「顺序不一致」并判红。

### 2.3 比 bank `meta` 与 `_meta.total_questions`

- `meta` 比 Rust `BankMeta` 契约的 4 个字段:`title` / `external` / `year` / `sourceNote`
  (`types.rs:128`),并复刻 Rust 的 serde 默认值(`external` 缺 → `false`,`year`/`sourceNote` 缺 → `null`)。
  Python 侧原始 meta 还带 `questionCount` / `volumes` / `mergeOf` / `public` / `derived` / `generated`
  —— 这些**不在 Rust 契约里**,Rust 结构上就装不下,比了是假差异 → 不比,只在报告里说明。
- `_meta.total_questions`:两侧互比 + **各自与 dump 里实际题数自洽**(声明 1768 但实际只有 1700 → 判红)。

### 2.4 `--self-test` 加 5 条「必须变红」的用例(`parity_check.py:541` `_red_cases` / `:625` `self_test`)

每条都**真的 fork 一个进程跑 CLI**(`_run_cli`),断言 **进程退出码 ≠ 0** —— 不是在同一个
Python 进程里调函数就算数。

### 2.5 默认阈值 1% → 0%(以及为什么)

两侧读的是**同一份语料**,parity 的定义就是「逐题完全一致」;真实语料实测 `0 / 1768 = 0.00%`,
说明精确一致**可达**。1% 的容差在 1768 题的分母下 = 「最多 17 道题可以静默地对不上」——
宽容反序列化悄悄清空 `analysis` 落在这 17 道里照样绿,而这正是 T1 要消灭的盲区。
实测(改字段、**只坏 1 道题**):阈值 1% → `rc=0`(绿),阈值 0% → `rc=1`(红)。
所以默认改成 0(任何差异都红);要容忍时用 `--threshold` / `PARITY_THRESHOLD=1.0` 显式放宽。

### 2.6 `dump_parity.sh`:自测提到第 1 步 + 比较不再被 `set -e` 打断

门禁自测必须**先**过,否则后面的「绿」没有意义;四步全部跑完再按比较结果退出,
保证「跑完」和「给出可解释的数字」永远同时成立。

---

## 3. GREEN 证据:新门禁在**同一批 fixture** 上全部变红

```
$ python3 scripts/parity_check.py --self-test ; echo "rc=$?"
[self-test] 一致样本: 0/100 → 判绿 ✓
[self-test] 变异 0.5%: 1/100 = 1.00% → 检测到差异 ✓
[self-test] 变异 2.0%: 2/100 = 2.00% → 检测到差异 ✓
[self-test] 变异 50.0%: 50/100 = 50.00% → 检测到差异 ✓
[self-test] 变异 2.0% → 判定为红 ✓
[self-test] 变异 50.0% → 判定为红 ✓
[self-test] 单侧全缺: 100/100 = 100.00% → 判红 ✓
[self-test] 双侧皆空:分母 0 → 判红 ✓
[self-test] 一致样本 CLI: rc=0 = 0 ✓
[self-test] 变异「两侧同一字段同时变空(空值拼写不同)」: 字段不一致 1/100 → CLI rc=1 ≠ 0 ✓
[self-test] 变异「一侧字段缺失 vs 另一侧空值」: 字段不一致 1/100 → CLI rc=1 ≠ 0 ✓
[self-test] 变异「同一 bank 内两题对调」: 顺序不一致 2 处 → CLI rc=1 ≠ 0 ✓
[self-test] 变异「bank meta 漂移」: meta 不一致 1 个 bank → CLI rc=1 ≠ 0 ✓
[self-test] 变异「_meta.total_questions 不一致」: total_questions 不一致 → CLI rc=1 ≠ 0 ✓
[self-test] OK — 门禁能区分一致(绿) / 有差异(红)
rc=0
```

同一批 fixture 直接跑 CLI(新脚本):

```
case=same                rc=0  ::  题目级 parity: 0 / 100 题不一致 (0.00%,阈值 0.00%)
case=empty_both_sides    rc=1  ::  ❌ parity FAIL:题目差异率 1.00% > 阈值 0.00%
case=missing_vs_empty    rc=1  ::  ❌ parity FAIL:题目差异率 1.00% > 阈值 0.00%
case=swap_two_questions  rc=1  ::  ❌ parity FAIL:2 处题目顺序不一致
case=meta_drift          rc=1  ::  ❌ parity FAIL:1 个 bank 的 meta 不一致
case=total_questions     rc=1  ::  ❌ parity FAIL:_meta.total_questions 不一致(python=100, rust=99); rust 侧 _meta.total_questions=99 与实际题数 100 不符
```

**旧脚本 vs 新脚本,同一批 fixture**(`--threshold 0`):

| fixture | 旧脚本 rc | 新脚本 rc | 结论 |
|---|---|---|---|
| `same` | 0 | 0 | 一致样本保持绿 ✓ |
| `empty_both_sides` | **0** | **1** | 盲区补上 ✓ |
| `missing_vs_empty` | **0** | **1** | 盲区补上 ✓ |
| `swap_two_questions` | 1 | 1 | 本来就红,现在报得更准(「顺序不一致」) |
| `meta_drift` | **0** | **1** | 盲区补上 ✓ |
| `total_questions` | **0** | **1** | 盲区补上 ✓ |

---

## 4. 端到端:在**真实 dump** 上人为破坏 → 必须红

`/tmp/t1-parity/rust_dump.json`(真实 Rust dump,1768 题)逐项破坏后跑 CLI:

```
$ python3 scripts/parity_check.py py_dump.json rust_bad_<case>.json ; echo rc=$?
case=field    rc=1  ::  ❌ parity FAIL:题目差异率 0.06% > 阈值 0.00%
                   (样本: json_banks/dtzx-safety(id=DTZX-s0019): 字段不同 → ['answerText'])
case=analysis rc=1  ::  ❌ parity FAIL:题目差异率 0.06% > 阈值 0.00%
                   (把某一题的 analysis 静默清空 —— 宽容反序列化丢字段的典型形态)
case=meta     rc=1  ::  ❌ parity FAIL:1 个 bank 的 meta 不一致
case=swap     rc=1  ::  ❌ parity FAIL:2 处题目顺序不一致
case=total    rc=1  ::  ❌ parity FAIL:_meta.total_questions 不一致(python=1768, rust=1767);
                         rust 侧 _meta.total_questions=1767 与实际题数 1768 不符
```

**注意 `case=field` 只坏 1 道题 / 1768 道 = 0.06%** —— 旧阈值 1% 下这是绿的,
新默认阈值 0 下是红的。这就是改默认阈值的直接理由(§2.5)。

---

## 5. 真实语料:数字与分母

```
$ bash scripts/dump_parity.sh /Users/hgxszhj/x_videos-dowloads/exam-lookup /tmp/t1-parity/final-run
[1/4] 门禁自测(必须能变红)...        ← 自测现在排第 1
...
[2/4] Python dump ...
dump_banks: wrote 1768 questions to /tmp/t1-parity/final-run/py_dump.json
[3/4] Rust dump ...
dump 写入 /tmp/t1-parity/final-run/rust_dump.json (1768 题, 来自 2 sources)
[4/4] 题目级比较 ...
题目级 parity: 0 / 1768 题不一致 (0.00%,阈值 0.00%)
  分母 = 参与比较的题目对数(python 1768 题 / rust 1768 题)
  bank meta: 0 / 17 个 bank 不一致(比对字段 title/external/year/sourceNote)
  题目顺序: 0 处不一致
  _meta.total_questions: python=1768, rust=1768 ✓
  ! 单侧独有 bank 5 个(不计入题目级分母,cards 覆盖见 T7):
    - crawl_cards/保密公开题-问答(缺于 python)
    - crawl_cards/公开问答-安康保密25题-问答(缺于 python)
    - crawl_cards/数字考点-问答(缺于 python)
    - crawl_cards/网信安-应知应会-问答(缺于 python)
    - crawl_cards/考点解析-问答(缺于 python)
✅ parity OK
✅ parity 流程全部通过(题目级比较 + 门禁自测)
$ echo $?
0
```

**分母现在是什么**:
- **1768 = 参与比较的题目对数**(按 id 配对后的题目槽位)。两侧题数相同(1768 / 1768),
  配对后没有孤儿槽位 → 分母 = 两侧题数,和 R-015 的口径一致,但现在**可复算**:
  Python 侧 = `dump_banks.py` 写出的题数,Rust 侧 = `exam-cli dump` 写出的题数,
  两者都等于 dump 里 `questions` 数组的长度总和,门禁自己还会交叉核对一遍。
- 另有三个**不摊薄进分母**、但**独立判红**的结构性指标:
  `bank meta`(17 个 bank)、`题目顺序`(0 处)、`_meta.total_questions`(1768 vs 1768)。
  这三个一旦漂移,即使题目字段 100% 相同,门禁也直接红 —— 这正是旧门禁看不见的部分。

---

## 6. 与 ticket 描述**矛盾**的地方(实测,不是推测)

### 6.1 「两题对调 → compare 相等」对旧代码**不成立**

旧 `compare()` 虽然按位置配对,但它比的是**整个归一化 dict**(含 `id` 字段),
所以两题对调在位置 0/1 上 `id` 就对不上 → 旧脚本照样报红(实测 `rc=1`)。
**旧代码真正的问题是「定位不到是哪一题」**,不是「看不见」。
新实现按 id 配对后,顺序差异单列为「顺序不一致」,报得更准;字段差异能直接指到
`json_banks/<bank>(id=XXX): 字段不同 → [...]`。

### 6.2 「两侧同时清空同一字段 → 绿」只在**空值写法不同**时成立

如果两侧用**同一种**写法表示「没有」(都是 `null`),那它们在语义上**确实相等**,
两方比较的门禁**原理上无法**判定 —— 要判它必须有第三份「期望值」参照物,
那不是 2-file 门禁能做的事。旧代码真正瞎掉的是**写法不同**的情况
(`""` vs `null`、键存在 vs 键不存在),这三者旧代码一律删掉。
新实现把这三种状态拆开,并把「键不存在 vs 存在但为空」明确区分(票面要求)。

### 6.3 语料是 **17 题库 / 1768 题**,不是「22 banks」

`22 = 17 个 json_banks + 5 个 crawl_cards`;那 5 个 crawl_cards bank 是 **0 题 / 1278 cards**
(R-015 已记录)。本 ticket 的「22 banks / 1768 Q」措辞沿用了 R-015 的口径,实测题库数 = 17。

### 6.4 默认阈值必须从 1% 改成 0%

否则「人为把 Rust 侧某个字段改坏 → parity 必须红」这条验收标准在真实语料上**不成立**
(1 道题 / 1768 = 0.06% ≤ 1% → 绿)。见 §2.5 / §4。

---

## 7. 仍然存在的盲区(**没有**被本 ticket 关掉)

| 盲区 | 影响 | 归属 |
|---|---|---|
| `crawl_cards` 5 个 bank 只在 Rust 侧 | Python 侧根本不产 cards,卡片语料 0 覆盖 | **T7** |
| Python 侧 meta 的 `questionCount`/`volumes`/`mergeOf`/`public`/`derived`/`generated` | Rust `BankMeta` 结构里装不下,不比(比了是假差异) | 结构性问题,非本 ticket |
| 两侧用**同一种**写法表示「没有」 | 两方比较原理上判不了 | 见 §6.2,需要第三份参照物才能关 |
| 单侧独有 bank **不判红**(只警告) | 否则真实语料会因 T7 未落地而永久红 | T7 落地后可改成判红 |
| parity **未接进 CI** | 判据再坏也只会静静变绿 | T3(`gh auth refresh` 阻塞中) |

---

## 8. 回归验证(native cargo,非 rtk 改写)

本轮改动只碰 Python,但仍按仓库规矩跑一遍 Rust 侧门禁。
**必须用绝对路径调 native cargo** —— 本机 `cargo` 会被 rtk hook 改写成浓缩输出,
改写后的「绿」不可信(R-016 记过改写后静默 rc=0 没干活的案例)。
用全新 `CARGO_TARGET_DIR`(worktree 内)强制冷编译,排除 warm-cache 假通过:

```
$ export CARGO_TARGET_DIR="$PWD/.cargo-verify-target"      # 全新目录 → 冷编译
$ /usr/local/bin/cargo test --locked --workspace ; echo rc=$?
     Running unittests src/main.rs (.../exam_app-...)
test result: ok. 23 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 4.02s
     Running unittests src/main.rs (.../exam_cli-...)
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
     Running unittests src/lib.rs (.../exam_engine-...)
test result: ok. 150 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 2.75s
   Doc-tests exam_engine
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
rc=0
# 合计 173 passed / 0 failed(= 改动前的 173 基线)

$ /usr/local/bin/cargo fmt --all -- --check ; echo rc=$?
rc=0                                    # 无 diff 输出

$ /usr/local/bin/cargo clippy --locked --all-targets -- -D warnings ; echo rc=$?
rc=0
# 唯一一条 warning 来自第三方依赖 block v0.1.6 的 future-incompat 提示,非本仓代码
```

---

## 9. Review

**成功路径**
1. 先造 fixture、拿**旧脚本**跑出 RED(4/5 变异是绿的),再动实现 —— 避免「改完自己信自己」。
2. 真实语料先量出「两侧 dump 的 14 个字段逐题完全一致」这一事实,才敢把空值写法**不再**归一化
   (否则会引入 1768 处假差异)。
3. `--self-test` 里用 `subprocess` 真跑 CLI 拿**进程退出码**,而不是同进程调函数。

**踩坑**
1. **误以为「对调」是旧门禁的盲区** —— 实测旧门禁会红(`id` 字段兜住了)。
   如果没先造 fixture 实测,就会照着 ticket 写一个「修了但本来就对」的东西。
2. **「空值归一化」不能一刀切** —— 直接保留 `None`/`""`/`[]` 会在真实语料上炸出假差异吗?
   实测**不会**(两侧写法本来就一致),但 `type` 必须单独归一化到 Rust 词表,否则
   「单选 vs single」会炸。
3. **阈值是隐藏的宽容** —— 1% 在 1768 题上是 17 道题,足以把「一整类字段被清空」藏进去。
4. `set -e` 会让 `dump_parity.sh` 在比较失败时**跳过自测** —— 自测必须排第 1。

**改进建议**
1. T7(cards 覆盖)落地后,把「单侧独有 bank」从警告改成判红,并给 `_meta` 加 cards 计数。
2. parity 接进 CI(T3 解阻塞后):workflow 里 `workflow_dispatch` 跑 `dump_parity.sh`。
3. 若将来要「两侧同时清空也判红」,需要引入第三份参照 dump(如 `banks/*.json` 原始文件
   直接派生的期望值),而不是继续加比较维度。
