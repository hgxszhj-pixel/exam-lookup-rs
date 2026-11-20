# R-038 — 检索的 bank 过滤在两条路径上失效(E-01 / E-02)

**轮次**:2026-11-20 通读全项目轮(T23b)
**集成分支**:`audit-2026-11-20`
**严重度**:P1 ×2(都是**静默返回错结果**,不报错)

## 1. 问题

`SearchQuery::with_bank(...)` 是 `--bank` 的落点。审计发现它在**两条**路径上被忽略:

| ID | 位置 | 缺陷 |
|---|---|---|
| **E-01** | `crates/exam-engine/src/search.rs::try_stem_exact` | SQL 是 `WHERE nqstem = ? LIMIT 1` —— **没有** bank 条件。而题干精确命中是检索的**第一条**路径(早于 FTS/LIKE),于是 `--bank a` 会直接返回**另一个 bank** 的同题干题。审计实测:过滤 `a`,返回的是 `z` 那道题。 |
| **E-02** | `crates/exam-engine/src/search.rs::try_fts_card` / `try_like_card` | 两段 SQL 都**没有** `src` 条件 ⇒ `with_bank` 对卡片检索是**空操作**。审计实测:过滤后仍返回另一个来源的卡片。 |

对比:题目检索的 FTS / LIKE 两条路径**是**带过滤的(`AND (? IS NULL OR q.src = ?)`),
所以缺陷只在「精确命中」与「卡片」这两处 —— 也因此更难被现有测试发现。

## 2. 改动

- `try_stem_exact` 改为接收 `&SearchQuery`,SQL 补上 `AND (? IS NULL OR src = ?)`,
  参数补 `bank, bank`(与 `try_fts` / `try_like` 的写法一致)。
- `try_fts_card` 的 WHERE 补 `AND (? IS NULL OR card.src = ?)`;
  `try_like_card` 的 WHERE 补 `AND (? IS NULL OR src = ?)`
  —— 注意原有 SQL 是 `WHERE title LIKE ? OR body LIKE ?`,加条件时**必须给 OR 段加括号**,
  否则 `AND` 只作用于后半句(过滤会漏)。

## 3. 验收(含「能让它红」的证明)

新增两条回归测试:`stem_exact_respects_bank_filter`、`card_search_respects_bank_filter`。

把修复回退(还原成修复前的 SQL)后:

```
$ cargo test --locked -p exam-engine --lib -- bank_filter
test search::tests::stem_exact_respects_bank_filter ... FAILED
test search::tests::card_search_respects_bank_filter ... FAILED
  过滤到 bank 'a' 时不该命中 bank 'b' 的题,实际:["b"]
  命中必须全来自 甲-问答,实际:["乙-问答", "甲-问答"]
test result: FAILED. 1 passed; 2 failed; 0 ignored; 0 measured; 187 filtered out
```

恢复修复后:

```
$ cargo test --locked -p exam-engine --lib -- bank_filter
test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 187 filtered out
```

全量:`cargo test --locked --workspace` → engine 190 / app 64 / cli 10 全绿;
`cargo clippy --workspace --all-targets -- -D warnings` → exit 0。

## 4. 测试为什么这么写(一个容易踩的坑)

第一次写这条测试时,fixture 里两个 bank 用**完全相同**的题干,断言「命中全来自 bank a」。
结果**回退修复后测试仍然绿** —— 因为 `LIMIT 1` 撞上哪一行取决于插入顺序,断言是**不确定的**。

改成两个 bank 各有一道**字面集合完全不相交**的题(「网络安全部署策略」vs「锅炉燃烧效率计算」),
断言改为「过滤后**不该**看到另一个 bank 的那道题」:
此时过滤生效 ⇒ 0 命中;过滤失效 ⇒ 精确命中返回别的 bank 的那一条 ⇒ 断言必红。

> 这里还踩到第二个坑:最初两题写作「甲题独有内容」/「乙题独有内容」,**共享**了
> 「题独有内容」这些 token,FTS 的 OR 匹配会合法命中另一个 bank 的题 ⇒ 断言同样不稳。
> **断言要确定,输入就必须不相交。**
