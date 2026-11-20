# R-032 — 纯函数层 property 测试(T11)

**轮次**:2026-11-20 通读全项目轮(T11)
**集成分支**:`audit-2026-11-20`

## 1. 问题

`parse.rs` / `search.rs` 的纯函数与 app 侧的判题纯函数此前只有**表驱动**用例 ——
钉的是**已知输入**。「`norm` 幂等」「`cjk_expand` 不丢字」这类**性质**一旦被破坏,
表驱动用例大概率还是绿的(它们只覆盖了作者当时想到的输入),而这些性质的破坏后果是
「检索静默失灵」—— 不报错,只是 0 命中。

## 2. 改动

新增 `proptest = "1"`(workspace 级,**只出现在 `[dev-dependencies]`**,不进产物依赖图),
并在三处加 property 测试:

| 文件 | 性质 |
|---|---|
| `crates/exam-engine/src/parse.rs` | `norm` 幂等 · `norm` 不吃 CJK 字符 · `cjk_expand` 只插空格不改写 · `cjk_expand` 不丢 CJK · `cjk_expand` 幂等 · `stem_of` 只切不写(结果是原文前缀)· `stem_of` 保留段的 CJK 逐字一致 |
| `crates/exam-engine/src/search.rs` | `escape_like` 的转义在**真 SQL**里只命中字面量那一行(真建表 / 真插干扰行 / 真查)· `build_fts_term` 的产物能被 FTS5 接受 · `build_fts_term` 与索引侧分词一致时能往返查回 |
| `crates/exam-app/src/ui/practice.rs` | 判题纯函数 `is_correct` 对答案键的顺序 / 分隔符 / 空白不敏感(多选)· 判断题的多种写法互相等价 |

`Cargo.lock` 同步更新(proptest 1.12.0),`cargo test --locked` 通过。

**两条 property 是「连着真 SQL 一起验」的** —— 老测试只断言 `escape_like` 的字符串形态,
从没让 SQLite 真的执行过;少了 `ESCAPE '\'` 它照样绿。

## 3. 验收(含「能让它红」的证明)

注入缺陷:`cjk_expand` 丢弃 CJK 字符「中」(改 `crates/exam-engine/src/parse.rs` 的 `cjk_expand`)。

```
### RED ###
$ cargo test --locked -p exam-engine --lib prop_tests
test parse::prop_tests::cjk_expand_never_drops_cjk_chars ... FAILED
test parse::prop_tests::cjk_expand_only_inserts_separators ... FAILED
test result: FAILED. 8 passed; 2 failed; 0 ignored; 0 measured; 178 filtered out
```

撤销注入后:

```
### GREEN ###
$ cargo test --locked -p exam-engine --lib prop_tests
test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 178 filtered out
```

全量:

```
$ cargo test --locked --workspace
engine 188 passed · app 64 passed · cli 10 passed   (0 failed / 0 ignored)
$ cargo clippy --workspace --all-targets -- -D warnings   # exit 0
```

测试数:248 → **262**(+14 条 property)。

## 4. 顺带发现

写 property 时撞到两个**真实缺陷**,记在 **R-033**(本轮不修,理由见该报告):
`stem_of` 不幂等;CJK + ASCII 混排查询的召回与排序异常。
