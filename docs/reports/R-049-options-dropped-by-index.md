# R-049 — 选项文本在**建索引**这一步被丢掉,练习页没法答(P1)

**轮次**:2026-11-20/21 通读全项目轮(T27)
**集成分支**:`audit-2026-11-20`

> 由用户截图触发:「界面中只有题目内容,没有每道题目需要选择的题目的内容?」

## 1. 现象

练习页(Practice)一题只显示题干,下面四个按钮是写死的 **A / B / C / D**,没有任何选项文本:

```
这次修订《中华人民共和国保守国家秘密法》新增了关于数据保密管理的专门规定,不包括（ ）。
按 A/B/C/D 选答,点击 提交
[ A ] [ B ] [ C ] [ D ]
```

而这些题问的是「**不包括**（ ）」「**下列哪项**」—— 没有选项文本根本没法答。

## 2. 根因:选项在索引层被丢掉(不是 UI 忘了渲染)

顺着数据流查下来,每一层都**以为**选项已经带着:

| 层 | 现状 |
|---|---|
| 语料 `banks/*.json` | ✅ 有:`[{"key":"A","text":"对涉密数据的管理作了原则规定"}, …]` |
| 引擎类型 `Question.options: Vec<BankOption>` | ✅ 有(`types.rs:152`) |
| **索引 `q` 表** | ❌ **没有 options 列** —— 列只有 `id, num, type, question, nq, nqstem, answer, answerText, analysis, src, chapter` |
| `exam-cli dump` | ✅ 有(它**从源数据** load,不走索引)⇒ 所以 parity 门禁也发现不了 |
| 练习页 | ❌ 只能渲染写死的 `["A","B","C","D"]` |

**索引层丢的**:`insert_load_result` 往 `q` 表插的时候压根没有 options 这一列 ——
`Question.options` 到这一步就没了。

> 为什么之前没人发现:这个洞**不违反任何契约**。类型对、测试全绿、clippy 干净、
> `exam-cli dump` 的字段集(与 Python 侧对齐)也没变 —— 只有**真机上的练习页**看得见。
> 而且它连「数据完整性」门禁都躲过了:parity 比的是两侧 dump,而 dump 走的是源数据。

## 3. 修法

### 3.1 索引层(schema 5)

- `q` 表加 `options TEXT` 列(存 JSON 数组 `[{"key":"A","text":"…"}]`)。
- `SCHEMA_VERSION` 4 → 5。
- `insert_load_result` 写入 options(`ON CONFLICT` 的更新集里也带上)。
- **迁移**:旧库(没有这一列)走 `ALTER TABLE q ADD COLUMN options TEXT` ——
  **加列不丢数据**,存量行这一列是 NULL(选项文本只有重建索引时才有)。
  迁移触发条件仍按仓库的老规矩:**看实际表结构,不看版本号**
  (`needs_migration()` 里加 `!has_column(conn, "q", "options")`)。

### 3.2 练习页

- `PracticeQuestion` 多带一个 `options: Vec<BankOption>`;
  查询多取一列,JSON 解析失败就当「没有选项」(老库 / 判断题)——
  **不让一个坏字段把整批题读挂**。
- 渲染:题库里有选项就渲染**真实选项文本**(竖排、整行可换行);没有才退回 A/B/C/D 字母。
  判题逻辑一个字没动。

## 4. 验收

**新增测试 4 条**:

| 测试 | 钉住什么 |
|---|---|
| `index::tests::options_survive_into_the_index` | 选项文本**活到索引里**(建索引不丢) |
| `index::tests::legacy_db_without_options_column_gets_it_added` | 旧库迁移后**补上这一列**,且**存量行不丢** |
| `ui::practice::batch_tests::practice_batch_carries_the_option_texts` | 选项文本**一路带到 UI** |
| `ui::practice::batch_tests::unparsable_options_fall_back_to_no_options` | 选项解析失败 ⇒ 当作没有选项,整批题仍读得出来 |

**真机**(用户自己的 4.4 MB 索引库上实跑):

```
迁移前:q 表无 options 列,user_version = 4
点「重建索引」→ 重建完成:banks=22 questions=1768 cards=1278 errors=0
迁移后:q 表有 options 列,user_version = 5,1768/1768 行都带上了选项文本
```

界面:练习页显示真实选项(A. 对涉密数据的管理作了原则规定 / B. 明确开展涉及国家秘密的… / …),
顶栏「DB: 就绪 (1768 题)」。**这条链路(按钮 → 线程 → 重建 → 换连接 → 状态 Ready → 渲染选项)
至此第一次被端到端验证过。**

全量:`cargo test --locked --workspace` → **281 passed**(277 → 281)· clippy 0 · fmt 0 ·
parity 门禁 rc=0(三个维度都绿)。

## 5. 一条教训(与 R-048 同源)

这条缺陷与 R-048 那两条一样:**静态审计全部看不见**。5 个分片 + 2 个 code-review 轴
没有一条抓到它 —— 因为它在类型上合法、在测试下是绿的、在 dump 契约上无痕。
**只有人打开界面、问一句「选项呢」才会现形。**

这已经是本轮第二次了(第一次是「首启动 DB 错误」)。结论写在这里,也写进 HANDOFF:
**真机烟测不是可选项,是这类缺陷唯一的发现手段。**
