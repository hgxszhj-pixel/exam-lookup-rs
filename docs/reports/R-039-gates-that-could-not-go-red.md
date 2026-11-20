# R-039 — 三处「本该红却绿」的洞(E-03 / C-02 / C-03)

**轮次**:2026-11-20 通读全项目轮
**集成分支**:`audit-2026-11-20`

这三条的共同形状:**一个「失败了」的状态被当成了成功**。修复原则一致 ——
失败要响亮,而且要有**能红的用例**钉住。

---

## 1. E-03(P1):缓存写失败时,source 每个 tick 重载一次

**位置**:`crates/exam-engine/src/scheduler.rs::schedule_sources`

**机制**:`load` 成功但**写 cache 失败** → store 里没有条目,而 `last_run` 已被刷新。
下一 tick 走 `Ok(None)` 分支,那里**无条件** `due: true` —— 于是忽略 `last_run` 与
`Interval`,这个 source **每个 tick** 都重载一次。审计实测:`Interval::Slow`(60 分钟)
也是每 tick 重载。节流档位被彻底绕过,源越多越容易雪崩。

**修复**:`Ok(None)` 分支改用 `lr_due`(与相邻的「读失败」分支同一套推理):
「没有缓存条目」**不等于**「该重新加载」;`last_run` 为 None(从没跑过)时 `lr_due`
仍是 true,首次加载不受影响。

**回归测试**:`scheduler::tests::missing_cache_entry_does_not_bypass_the_interval`
—— tick 一次 → 删掉缓存条目(模拟写丢失)→ 间隔未到时 tick 必须**不加载**;
间隔到了之后仍要能正常刷新(防止把修复做成「永不刷新」)。

**能红的证明**:

```
# 把 due: lr_due 还原成 due: true
$ cargo test --locked -p exam-engine --lib -- scheduler::tests::missing_cache
test scheduler::tests::missing_cache_entry_does_not_bypass_the_interval ... FAILED
test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 190 filtered out
```

> 写这条测试时踩了个坑:「本轮不 due」时 tick **不产生任何 outcome**(只给跑过的
> source 记一条),所以断言得写成「outcome 为空」而不是 `outcome[0].skipped`。

---

## 2. C-02(P1):CLI 在「一个题都没进索引 / source 全炸」时仍退出 0

**位置**:`crates/exam-cli/src/main.rs` 的 `build_index` / `run_tick` / `run_scheduler`

**机制**:三个函数都只**打印**问题,不反映在退出码上。审计实测:

```
$ exam-cli --data-root /tmp/emptyroot index --out /tmp/x.db --rebuild
已构建索引:/tmp/x.db (5 bank, 0 题, 1 错误)
$ echo $?
0                                   ← 一个题都没进索引,退出码 0
$ exam-cli --data-root /tmp/emptyroot tick --cache /tmp/c.db
json_banks  slow (60min) expired  0  0 false  schema invalid at .../banks: ...
crawl_cards slow (60min) expired  0  0 false  schema invalid at .../crawl: ...
$ echo $?
0                                   ← 两个 source 全炸,退出码 0
```

**后果**:任何 `exam-cli index … && exam-cli search …` 型的 CI 步骤,都会在
**空索引**上判定成功。R-027 刚把 `TickOutcome.error` 从「静默」改成「可上报」,
到 CLI 边界又退化成了「只打印」。

**修复**:
- `index`:`stats.questions == 0` ⇒ 非零退出(索引里一道题都没有 = 没干成活)。
- `tick` / `run`:任一 outcome 带 `error` ⇒ 非零退出(刷新不完整)。

**回归测试**(`crates/exam-cli/tests/cli_integration.rs`,新增 3 条):
`index_fails_loudly_when_nothing_was_indexed` · `index_succeeds_on_a_real_bank`
(防止把修复做成「永远失败」)· `tick_fails_loudly_when_a_source_fails`。

**能红的证明**:

```
# 把 index 的检查短路掉(&& false)
$ cargo test --locked -p exam-cli --test cli_integration -- index_fails_loudly
test index_fails_loudly_when_nothing_was_indexed ... FAILED
  索引为空时必须非零退出;stdout=已构建索引:…/q.db (0 bank, 0 题, 0 错误)
test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 11 filtered out
```

---

## 3. C-03(P1):perf 门禁里唯一没有自证的 bench

**位置**:`crates/exam-engine/benches/perf.rs::build_index`

**机制**:同文件另外 5 个 bench 都自证(`search_fts` 断言命中非空且全是 `MatchKind::Fts`;
`load_json_banks` 断言结果集非空),而 `build_index` 把 `BuildStats` 直接 `black_box` 掉,
**从不断言**。文件头自己写着规矩:「每个 bench 要自证测的是它名字声称的那条路径」。

**为什么这特别危险**:`index.rs` 只在「一个 bank 都没进来」时才判整体失败。于是
「题库读不出来、索引建了个空壳」这种回归 → rebuild 变得**更快** → p25 从 ~20 ms
塌到 ~9 ms → **门禁刷绿**。空索引的「性能优化」被判成通过。

**修复**:给 `build_index` 补自证 —— 断言 fixture 的实际产出
(2 个 bank / 201 题 / 200 卡 / 0 错误;期望值直接来自 `write_bank_json` 与
`write_crawl_json` 的写入量,不是「跑一遍看它是多少」)。

**能红的证明**(注入「题库文件读不出来」的回归:让 fixture 不写 bank 文件):

```
$ cargo bench --locked -p exam-engine --bench perf
├─ build_index  ✗ build_index 自证失败:期望 2 bank / 201 题 / 200 卡 / 0 错误,
│                        实际 1 bank / 0 题 / 200 卡 / 1 错误
  ✓ perf gate build_index  p25  8.772 ms (median 8.939 / min 8.455 / max 11.622) ≤ 21.000 ms
```

**这一行输出就是整条 bug 的形状**:门禁本身仍然报 ✓(因为索引空了 → rebuild 变快),
只有自证把它抓住。撤销注入后:

```
├─ build_index  ✓ perf gate build_index  p25 16.174 ms ≤ 21.000 ms
```

## 4. 汇总验收

```bash
cargo test  --locked --workspace   # engine 191 / app 64 / cli 13 全绿,0 failed
cargo clippy --workspace --all-targets -- -D warnings   # exit 0
cargo bench --locked -p exam-engine --bench perf        # 6 个门禁全绿
```

测试数:262 → **268**。
