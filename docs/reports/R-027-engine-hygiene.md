# R-027 — 引擎卫生:调度器吞错、间隔档位失效、TOCTOU、tags 污染

**日期**:2026-11-16 · **来源**:审计 `docs/reports/2026-11-13-lot-map-research-and-code-audit.md` §2.4 LOW
**票号**:T15(计划文件 `docs/plans/2026-11-13-blind-spot-hunt.md`)
**改动文件**:`crates/exam-engine/src/{scheduler,cache,types}.rs`、`crates/exam-engine/src/source/{mod,crawl_cards}.rs`

> **来源说明(诚实记录)**:实现由一个 subagent 完成,会话在收尾前被 **API 配额耗尽(429)**
> 中断。集成方从它的工作树抢救出未提交改动,补完了中断处,并**独立重跑全部验收命令**。
> 合并时还发现并修好了一处中断留下的编译错误(见下"中断残留")。

---

## 缺陷

### 1. 调度器吞掉缓存**读**错误 → 每 tick 全量重载,且无任何日志

`crates/exam-engine/src/scheduler.rs:134` 对缓存 `get` 的结果用 `.ok()` 压成"无缓存" →
`should_refresh` 恒为 `true` → **每个 source 每个 tick 都全量重载**(实测每 500ms 一次全量解析),
调用方完全看不到失败。

### 2. 调度器吞掉缓存**写**错误 → 缓存永不更新,同样静默

`crates/exam-engine/src/scheduler.rs:210`:`let _ = self.cache.lock()...upsert(&entry);` —— 结果整个丢弃。
写失败 → 缓存不更新 → 与上一条同一种"每 tick 全量重载",同样没有信号。

### 3. 6 处 `.expect("cache mutex poisoned")` → 中毒即 panic 打死调度线程

`crates/exam-engine/src/scheduler.rs` 的 132 / 197 / 228(生产代码)与 382 / 416 / 461(测试)。
锁中毒(持锁期间 panic)之后,后续每次访问缓存都 panic,调度线程直接死掉。

### 4. `should_refresh` 忽略 interval → 源的分档档位形同虚设

```rust
// crates/exam-engine/src/cache.rs:96
pub fn should_refresh(entry: Option<&CacheEntry>, _interval: Interval, now: i64) -> bool
```
参数名带下划线前缀 = 根本没被用。是否刷新只看缓存条目自己的 `ttl_secs`,
于是把一个 source 的 `Interval` 从 `Slow` 改成 `Fast` 对已缓存条目**毫无影响**。

### 5. `load_json_bounded` 的 TOCTOU → 64 MiB 上限可被绕过

```rust
// crates/exam-engine/src/source/mod.rs:159
let meta = std::fs::metadata(path)?;      // 看大小
if meta.len() > max_bytes { return Err(...) }
std::fs::read(path)?                       // 再读 —— 两次调用之间文件可以变大
```
`metadata()` 与 `read()` 之间文件被改大,cap 就失效了。

### 6. `_src`(语料库定义句)被塞进 `tags`

`crates/exam-engine/src/source/crawl_cards.rs:191` 把卡片的 `_src`(来源说明)截断到 60 字后 push 进 `tags`。
`tags` 是**分类命名空间**(章节 / 书名),混入归属说明会污染标签展示,并混进卡片检索。

> **集成方补的一条(原实现只做了一半)**:`_src` 被挪到 `CardItem.source_note`
> 之后,**`card` 表并没有这一列**,`index.rs` 的 INSERT 也只写 5 列 ——
> 归属信息在**落盘时整个丢掉**。从"污染 tags"变成了"干脆没有"。
> 集成方把链子接完整了:`CardItem.source_note` → `card.source_note` 列 →
> `CardHit.source_note` → UI 显示,并补了两条「能让它红」的用例(见验收节)。

---

## 修法

1. 缓存读失败 → 记为该 source 的 error 并上报(`TickOutcome.error`),不再压成"无缓存"。
2. 缓存写失败 → 同样上报,不静默。
3. 锁中毒 → 不 panic,转成可上报的错误。
4. `should_refresh` 让 interval 真正参与判定,并把新规则写进文档与单测。
5. 改成**读一次**再按实际字节数判 cap(不再 metadata + read 两步)。
6. `_src` 单独给 `CardItem` 加一个 `source_note` 字段承载,不再混进 `tags`;
   旧的 60 字截断也随之取消(截断本来只是为了给 tag 控长)。

---

## 验收(实跑)

```
$ /usr/local/bin/cargo test --locked --workspace
   exam-engine 172 passed / 2 ignored
   → 241 passed / 0 failed / 2 ignored
```

**关键点**:原本被 `#[ignore]` 钉红的用例(T4a 写的"R-016 P2-7 已知未修"6 条),
其中 **4 条转为常跑并通过** —— ignored 数从 6 降到 2。这些用例原先是
"证明缺陷存在"的钉子,现在缺陷被修掉了,钉子就变成回归网。

新增测试:

- `cache_write_error_is_surfaced_instead_of_being_discarded`
- `cache_read_error_does_not_cause_a_full_reload_storm`
- `src_definition_is_not_mixed_into_tags`
- `card_without_question_is_skipped_and_reported`
- `card_without_answer_is_kept_with_empty_body`
- `load_json_bounded_never_returns_more_bytes_than_the_cap_while_file_grows`

### 中断残留(集成方修的)

合并时 `crawl_cards.rs` 编译不过:

```
error[E0609]: no field `src` on type `RawCardFile`
   --> crates/exam-engine/src/source/crawl_cards.rs:213:14
```

该 agent 把逐卡片的循环变量 `raw_card` 误写成文件级变量 `raw`,而 `_src` 字段
在 `RawCard` 上、不在 `RawCardFile` 上。已改为 `raw_card.src`。

---

## 未修 / 留待下轮

- `Interval` 的新刷新规则只改了判定,**没有**把已缓存条目的 `ttl` 按新档位回填
  (存量缓存仍按旧 ttl 过期一次,之后自然按新规则走)。
- `scheduler.rs` 的调度循环本身仍是**阻塞** `run_loop_for`,没有 async runtime;
  `docs/engine-design.md` 里写的 "tokio" 始终没有引入(见 R-007 的取舍)。
