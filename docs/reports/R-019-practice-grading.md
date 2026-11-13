# R-019:练习页判题逻辑抽纯函数 + 表驱动测试(2026-11-13)

**Ticket**:T5(计划 `docs/plans/2026-11-13-blind-spot-hunt.md`)
**改的文件**:`crates/exam-app/src/ui/practice.rs`(唯一代码文件)
**分支**:`ticket/T5-grading`(base = `blind-spot-hunt-2026-11-13` @ `545d6cb`)
**一句话**:判题谓词从「子串包含」改成「按题型的纯函数」,并用 47 条表驱动用例钉死。

---

## 1. 缺陷

原实现(`practice.rs:109`,render 闭包内):

```rust
let correct_contains = cur.correct.to_uppercase().contains(&pick.to_uppercase());
```

根因在索引层:`crates/exam-engine/src/index.rs:414` 把多答案拼成一列 ——

```rust
let answer = q.answer_keys.join("/");
```

于是 `q.answer`(= practice 页读的 `cur.correct`)的形态是:

| 题型 | `q.answer` 实际形态 | 旧谓词 `contains` 的后果 |
|------|--------------------|------------------------|
| 多选 | `"A/B"` | 用户只选 A → **判对**,且**不进错题本** |
| 填空 | `"30分钟"` | 用户填 `"3"` → **判对**(子串) |
| 单选 | `"A"` | 恰好等价,但 `"AB"` vs `"A"` 会误判对 |
| 判断 | `"A"` | 文本形式 `"正确"` vs `"对"` → **判错**(语义对也错) |
| 边界 | `correct=""`, `pick=""` | `"".contains("")` = true → **空题判对** |

「答对的题不进错题本」是最严重的一条:多选题只要蒙中一个字母就整题消失,用户
**永远不知道自己漏选了什么**。

## 2. 真语料核对(语义不是拍脑袋)

语义必须落在真实数据形态上,否则修完还是错的。核对
`/Users/hgxszhj/x_videos-dowloads/exam-lookup/banks/` 下 **17 个 bank JSON / 1768 题**:

| 事实 | 数值 | 对实现的影响 |
|------|------|-------------|
| 题型分布 | `single` 1096 / `multiple` 306 / `judge` 366 | **没有 `fill` 题型**(见 §6 局限) |
| `answer_keys` 长度 | 单选/判断题恒为 1(1462 = 1096+366);多选题 2~6 个(306) | `join("/")` 后多选答案必然形如 `"A/B/C"` |
| 多选 `answer_keys` 元素 | 100% 是单个 ASCII 字母(异常条目 **0** 个) | 不需要处理 `"Ａ"` 之类的答案键 |
| **判断题 `answer_keys`** | **恒为 `["A"]`(226 题)或 `["B"]`(140 题)** | 判断题在 DB 里的答案是字母,不是「正确/错误」 |
| **判断题 A/B ↔ 正确/错误** | **366 题 100% 一致,零例外**:`A`↔`正确`/`对`,`B`↔`错误`/`错` | `A`=真、`B`=假 是**语料事实**,不是约定 |
| `answers_*.json` 叠加层 | 3 个文件,`answerKeys` 同样是字母;Rust 侧 `json_banks` 跳过 `answers_*` 前缀文件 | 不影响 `q.answer` 的形态 |

**结论**:判断题语义必须**同时**支持字母形式(`A`/`B`,DB 里真实存在的形态)和
文本形式(`正确`/`对`/`true`/`T` ↔ `错误`/`错`/`false`/`F`,brief 要求的)。

## 3. 实现:抽出的纯函数

`crates/exam-app/src/ui/practice.rs`:

```rust
pub(crate) fn is_correct(correct: &str, picked: &str, qtype: &QuestionType) -> bool
```

### 3.1 语义表(精确规则)

| 题型 | 规则 | 例子 |
|------|------|------|
| `Multiple` | 集合相等:两侧按 `/`、`、` 切分 → 每段归一化 → 排序去重 → 比集合(**顺序无关**) | `"A/B"` vs `"B/A"` → 对;`"A/B"` vs `"A"` → **错** |
| `Single` | 归一化后**严格相等** | `"A"` vs `"a"` → 对;`"AB"` vs `"A"` → **错** |
| `Judge` | **布尔等价**;认不出的写法退回严格相等 | `"A"` vs `"A"` → 对;`"正确"` vs `"对"` → 对;`"正确"` vs `"错误"` → 错 |
| `Fill` | 归一化后**精确相等**(绝不做子串) | `"30分钟"` vs `"30分钟"` → 对;`"30分钟"` vs `"3"` → **错** |
| `Unknown` | 归一化后严格相等(保守默认,永不走 `contains`) | `"AB"` vs `"A"` → **错** |

**「归一化」= 全角 → 半角 + 去首尾空白 + 连续空白压成一个空格 + 小写。**

- 全角折叠(`U+FF01..=U+FF5E` → ASCII,`U+3000` → 空格):中文输入法默认打出全角数字/字母,
  用户手输的 `３０分钟` 应当跟题库的 `30分钟` 判成同一个。
- 归一化**不做**去标点、不做繁简转换 —— 那些没有语料依据,不做。

### 3.2 判断题布尔化表

```
真: a | t | true | 对 | 正确
假: b | f | false | 错 | 错误
认不出 → None → 退回「归一化后严格相等」(而不是 contains)
```

### 3.3 顺带的最小改动(不重构 UI)

| 改动 | 为什么必须 |
|------|-----------|
| `SELECT id, src, question, answer, type FROM q LIMIT 20` | 判题要按题型分语义,**必须**把题型取出来 |
| `PracticeQuestion` 加 `qtype: QuestionType` 字段 | 同上 |
| `QuestionType::from_str_loose(r.get::<_, Option<String>>(4)?...)` | `q.type` 存的是 `QuestionType::as_str()`;`from_str_loose` 兼容 `"single"`/`"单选"`/`"single_choice"` 等多种写法,老库里存中文题型标签也能解析;NULL → `""` → `Unknown` → 保守默认 |

**没有**改练习页的布局、按钮、选项渲染、错题本写入逻辑。

## 4. RED → GREEN 证据

### 4.1 RED —— 同一份测试表 + 旧谓词

临时把 `is_correct` 的函数体换成旧实现(`correct.to_uppercase().contains(&picked.to_uppercase())`),
其余(测试表、helper)不变:

```
$ cargo test --locked -p exam-app

---- ui::practice::grading_tests::is_correct_matches_table stdout ----
thread 'ui::practice::grading_tests::is_correct_matches_table' panicked at crates/exam-app/src/ui/practice.rs:359:9:
判题语义不符 (23 条失败):
multi/只选一个 → 错(旧 contains 判对): is_correct("A/B", "A", Multiple) = true, 期望 false
multi/只选另一个 → 错(旧 contains 也判对): is_correct("A/B", "B", Multiple) = true, 期望 false
multi/顺序无关 → 对: is_correct("A/B/C", "C/B/A", Multiple) = false, 期望 true
multi/顿号分隔 → 对: is_correct("A、B", "B/A", Multiple) = false, 期望 true
multi/无分隔的 AB 算一个整体 → 错: is_correct("AB", "A", Multiple) = true, 期望 false
multi/少选一个 → 错: is_correct("A/B/C", "A/B", Multiple) = true, 期望 false
single/全角字母 == 半角 → 对: is_correct("Ａ", "A", Single) = false, 期望 true
single/子串不算对(旧 contains 判对): is_correct("AB", "A", Single) = true, 期望 false
judge/正确 vs 对 → 对(旧 contains 判错): is_correct("正确", "对", Judge) = false, 期望 true
judge/正确 vs true → 对: is_correct("正确", "true", Judge) = false, 期望 true
judge/正确 vs T → 对: is_correct("正确", "T", Judge) = false, 期望 true
judge/错误 vs false → 对(同义): is_correct("错误", "false", Judge) = false, 期望 true
judge/错误 vs F → 对(同义): is_correct("错误", "F", Judge) = false, 期望 true
fill/子串 → 错(旧 contains 判对): is_correct("30分钟", "3", Fill) = true, 期望 false
fill/子串(分钟) → 错: is_correct("30分钟", "分钟", Fill) = true, 期望 false
fill/全角数字 == 半角 → 对: is_correct("30分钟", "３０分钟", Fill) = false, 期望 true
fill/连续空白压成一个 → 对: is_correct("30 分钟", "30  分钟", Fill) = false, 期望 true
边界/单选空选择 → 错: is_correct("A", "", Single) = true, 期望 false
边界/多选空选择 → 错: is_correct("A/B", "", Multiple) = true, 期望 false
边界/判断空选择 → 错: is_correct("A", "", Judge) = true, 期望 false
边界/填空空选择 → 错: is_correct("30分钟", "", Fill) = true, 期望 false
边界/全空 → 错: is_correct("", "", Single) = true, 期望 false
边界/未知题型不走包含(旧 contains 判对): is_correct("AB", "A", Unknown) = true, 期望 false

---- ui::practice::grading_tests::multi_partial_pick_is_never_correct stdout ----
assertion failed: !is_correct("A/B", "A", &QuestionType::Multiple)

---- ui::practice::grading_tests::fill_substring_is_never_correct stdout ----
assertion failed: !is_correct("30分钟", "3", &QuestionType::Fill)

test result: FAILED. 23 passed; 3 failed; 0 ignored; 0 measured; 0 filtered out; finished in 3.96s
```

**23 条表用例 + 2 条聚焦用例全部红**,且红的原因正是 brief 里点名的三个 bug:
`"A/B"` vs `"A"` 判对、`"30分钟"` vs `"3"` 判对、`"正确"` vs `"对"` 判错。

### 4.2 GREEN —— 换成按题型分语义的实现

```
$ cargo test --locked -p exam-app

test result: ok. 26 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 4.06s
```

### 4.3 全量 + 门禁

```
$ cargo test --locked --workspace
running 26 tests
test result: ok. 26 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 4.04s
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
running 150 tests
test result: ok. 150 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 2.80s
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s

$ cargo fmt --all -- --check      # 无输出 = 通过
$ cargo clippy --locked --workspace --all-targets -- -D warnings
Finished `dev` profile [unoptimized + debuginfo] target(s) in 1m 02s
# exit 0
```

| 指标 | 改前 | 改后 |
|------|------|------|
| `practice.rs` 测试数 | **0** | **3**(1 条 47 例的表驱动 + 2 条聚焦回归) |
| `exam-app` 测试数 | 23 | **26** |
| 全工作区测试数 | 173 | **176**,全绿 |

## 5. 测试覆盖清单

47 条表驱动用例(`CASES`),每条一句人话描述 + 期望值:

- **多选**(12):只选一个错 / 只选另一个错 / 全集对 / 顺序无关对 / 顿号分隔对 /
  `"AB"` 当整体错 / `"AB"` 与自己对 / 多选一个错 / 少选一个错 / 单字母答案对 /
  大小写无关对 / 空标准答案错
- **单选**(7):一致对 / 选别错 / 大小写无关对 / 全角 `Ａ` 对 / 首尾空白对 /
  `"AB"` vs `"A"` 错 / 空标准答案错
- **判断**(13):`A`=真选 A 对 / 选 B 错 / `B`=假选 A 错 / 选 B 对 /
  `正确`vs`对` 对 / `正确`vs`true` 对 / `正确`vs`T` 对 /
  `错误`vs`错` 对 / `错误`vs`false` 对 / `错误`vs`F` 对 / `正确`vs`错误` 错 /
  认不出的写法退回严格相等(同值对、异值错)
- **填空**(8):一致对 / `"3"` 错 / `"分钟"` 错 / 全角数字对 / 连续空白对 /
  大小写对 / 首尾空白对 / 差一个字错
- **边界**(7):四种题型空选择都错 / 全空错 / 未知题型严格相等对 / 未知题型不走包含错

另有 2 条聚焦回归:`multi_partial_pick_is_never_correct`、`fill_substring_is_never_correct`。

## 6. 已知后果 / 局限(必须让上层知道)

1. **练习页没有多选输入**。UI 只有 A/B/C/D 四个**单选**按钮(`picked: Option<String>`),
   多选题用户最多只能交一个字母。修复前这类题蒙中一个字母就「判对」,
   **修复后必然判错并进错题本**(306/1768 = 17% 的题)。
   这是**语义正确**的结果(用户确实没答全),但练习页缺多选 UI 是**另一个产品缺陷**,
   本 ticket 按 brief「不重构练习页」未动。**建议另开一个 ticket 补多选输入。**
2. **真语料里没有 `fill` 题型**,`Fill` 分支目前只有测试保护、没有真实数据验证。
   实现按 brief 的规则(归一化后精确相等)写死,等真有填空题时再复核。
3. **判断题的括号变体没覆盖**。真语料 `answerText` 里有 `对（与原文一致）`(15 条)、
   `错（原文是 2年）`(1 条)这类带括号的写法;`truthy()` 只做**精确匹配**,认不出就退回严格相等。
   但 `q.answer` 来自 `answer_keys`(恒为 A/B),这些变体**到不了练习页**,故未加前缀匹配
   (不写没有调用路径的代码)。若将来改读 `answerText`,需要补前缀匹配。
4. **只改了练习页**。`exam-cli` / 检索 / 导出等其它读 `q.answer` 的地方没动,
   本次也没发现它们有判题逻辑(CLI 只 dump,不做判分)。

## 7. 审阅

**成功路径**:先核对真语料(而不是照着 brief 的假设写),发现 judge 的答案在 DB 里
是字母 `A`/`B` 而不是「正确/错误」—— brief 的假设只对了一半;据此把布尔化表设计成
**字母形式 + 文本形式**都支持,两边都不漏。测试表按真语料的题型/答案形态逐条写,
不是编几个好看的例子。

**踩坑**:

1. **我自己写错了 3 条期望值**。首版把 `correct="错误"` vs `picked="错"` 期望成
   「错」,语义上却是「用户答对了」= 对。GREEN 阶段被实现打脸后核对 brief 的
   「布尔等价」定义,确认是**期望值写错、实现没错**,改的是测试不是实现。
   —— 这次是 RED 阶段没暴露(旧谓词在 `错误`/`错` 上恰好也返回 true),
   说明「旧实现碰巧对了」的单条用例区分力有限,**表驱动必须成组看**。
2. **rustfmt 会把表驱动用例炸成 370 行**(每条 `Case` 展开 8 行),表就看不出是表了。
   加 `#[rustfmt::skip]` 保住「一行一条」的读法。
3. `cp` 备份/还原的过程中多带了两个尾随空行,`cargo fmt --check` 报错 —— 门禁有效。

**改进建议**:

1. 练习页补多选输入(见 §6.1),否则多选题在练习页恒判错。
2. 判题纯函数目前在 `exam-app` 里。若 CLI / 导出将来也要判题,应下沉到 `exam-engine`
   (那边已有 `QuestionType` 和真实语料形态的测试基建)。本 ticket 按 brief 约束
   只动 `practice.rs`,故未下沉。
3. `is_correct` 目前只测纯函数,没测「判错 → 写错题本」这条链路(需要 DB fixture)。
   `practice.rs` 原本 0 测试,SSR 渲染测试(如 `settings.rs` 的 `ssr_tests` 那样)
   是下一步低成本补法 —— 建议加一条 SSR 测试,断言「多选题只选一个 → 页面出现 ✗ 且错题本 +1」。

**踩坑之外的可复算性**:§2 的语料统计可用 `banks/*.json` 直接重跑核对;
RED/GREEN 的每条命令与原始输出都在本报告里,任何人可以按 §4 的顺序复现。
