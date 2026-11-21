# R-040 — engine 死代码清理与剩余缺陷修复

**轮次**:2026-11-20 通读全项目轮(T22b + T23a)
**集成分支**:`audit-2026-11-20`
**审计来源**:`docs/plans/2026-11-20-full-project-audit.md` §2.2(engine 分片 + 死代码分片)

## 1. 做了什么

| ID | 内容 | 处理 | file:line(现状) |
|---|---|---|---|
| **E-04** | `rebuild().banks` 与 `stats().banks` 在同一个库上不一致(5 vs 3) | **统一口径**:`banks` 现在定义为 `q.src` ∪ `card.src` 的 distinct 个数 —— 与 `IndexBuilder::stats` 用的是同一个查询,两者永远对得上。测试 `rebuild_banks_agrees_with_stats_banks` 钉住 | `index.rs:477-483`(口径定义)· 测试 `index.rs:1072` |
| **E-05** | `meta.last_rebuild_at` 里存的是 `unix:<secs>`(函数叫 `now_iso8601`,值不是 ISO-8601) | `now_iso8601()` 现在真的返回 ISO-8601 时刻;注释写明「键叫 `last_rebuild_at`,值就该是一个时刻」 | `index.rs:277`(写入)· `index.rs:934`(实现) |
| **E-06** | `cache.rs` 的 `fetched_at = i64::MIN` 整数溢出(debug panic / release 永不刷新) | 改成 `saturating_sub(...).max(0)`。三条测试钉住 | `cache.rs:84` · `cache.rs:150` · 测试 `cache.rs:636` |
| **E-07 / DC-05** | `build_with_source` 是仅测试用的**第二条**建索引路径,**跳过 `init_schema`/迁移** ⇒ 旧库上每行 `ON CONFLICT` 失败 ⇒ **0 题、`issues` 为空、却返回 `Ok`**(静默丢数据) | **删掉这条路径**,测试改走 `IndexBuilder`。新增 `rebuild_on_legacy_db_migrates_then_indexes_questions` —— 直接钉住「旧库先迁移再入库」这条以前没有覆盖的路径 | 原 `index.rs:890` + `lib.rs:26` 的 re-export(均已删)· 新测试 `index.rs:1740` |
| **E-09** | 两个 source 各有一份手搓 `tempdir` helper(而 `tempfile` 已是 dev-dep) | 两处都改用 `tempfile::TempDir` | `source/json_banks.rs:264` · `source/crawl_cards.rs:277,281` |
| **E-10** | `.bak` 跳过规则不可达(扩展名判断先触发) | **保留行为、但把语义写清楚**:`<name>.json.bak` 由扩展名过滤挡掉,`<name>.bak.json` 由 `BACKUP_SUFFIX` 规则挡掉。测试 `load_skips_backup_files_in_both_suffix_orders` 钉住**两种后缀顺序**都被跳过 | `source/json_banks.rs:23-24,102,148,161` · 测试 `source/json_banks.rs:499` |
| **E-11** | `let base_now = …; let _ = base_now;` 死变量 | 删掉 | 原 `scheduler.rs:373,383`(已删) |
| **DC-06 / E-08** | `parse_options` / `to_bank_options` / `norm_borrowed`(~90 行,只有 parse.rs 自己的测试在调) | 全部删掉(含它们的测试)。`BankOption` 本身保留 —— 它仍是公开数据模型的一部分 | 原 `parse.rs:228,298,308`(均已删) |
| **DC-07** | `Scheduler::len` → `is_empty` 死链 | 两个都删掉;测试改写为 `new_scheduler_has_no_due_sources` | 原 `scheduler.rs:118`(已删) |
| **DU-01** | `is_cjk` 在 `parse.rs` 与 `search.rs` 逐字节重复 | 只留 `parse.rs` 一份,改成 `pub(crate)`;`search.rs` 改调它。测试 `is_cjk_covers_unified_ext_a_and_compat` | `parse.rs:220`(唯一一份) |

## 2. 顺带的重构(为了能删干净)

`search.rs` 的测试夹具原本散落着 5 个各自 `build_with_source` 的副本;删掉那条路径后,
它们被统一成一个 `Fixture` 结构(内部用 `Deref` 包装 `Connection`,调用点不用改)。
`rebuild_indexes_json_banks_source_round_trip` 钉住「走 `rebuild` 也能把 json_banks 的题索引进去」。

## 3. 验收

```bash
cargo test  --locked --workspace
  engine 195 passed(+4) · app 64 · cli 13 —— 0 failed / 0 ignored
cargo clippy --workspace --all-targets -- -D warnings   # exit 0
cargo fmt --all -- --check                              # exit 0
```

测试数:268 → **272**。

## 4. 一条方法论

E-07 那条最值得记:`build_with_source` 之所以「跳过迁移」,是因为它**从来只被测试调用**,
而测试用的库永远是新建的空库 —— 于是那条路径的「不迁移」缺陷在测试里**永远看不出来**。
删掉它不只是清理死代码,更是**删掉一个假的建索引路径**:现在全仓只有 `IndexBuilder` 一条,
它一定会先 `init_schema` + 迁移。
