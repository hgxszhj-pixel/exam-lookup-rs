# R-028 — UI 响应性 + 练习页卫生

**日期**:2026-11-16 · **来源**:审计 `docs/reports/2026-11-13-lot-map-research-and-code-audit.md` §2.4 M4 / LOW
**票号**:T16(计划文件 `docs/plans/2026-11-13-blind-spot-hunt.md`)
**改动文件**:`crates/exam-app/src/ui/{ask,cards,practice}.rs`

> **来源说明(诚实记录)**:实现由一个 subagent 完成,会话在收尾前被 **API 配额耗尽(429)**
> 中断,**停在 practice 页做一半的状态**。集成方从它的工作树抢救出未提交改动,
> 补完了中断处,并**独立重跑全部验收命令**。本 ticket 的两处 N 项(见文末)未做。

---

## 缺陷

### M4a — 搜索跑在 UI 线程上,每敲一键一次全表扫描

`crates/exam-app/src/ui/ask.rs` 与 `crates/exam-app/src/ui/cards.rs` 都把 `oninput` 直接接到 `state.search(...)` / `state.search_cards(...)`:

- 查询**同步跑在 Dioxus UI 线程**上 → 窗口卡住;
- 搜索的 LIKE 兜底是 `q.nq LIKE '%…%'`(**全表扫描**,题库约 1768 行);
- 中文输入法**组字期间每敲一个字都触发一次 `oninput`** → 每键一次全表扫描;
- 附带伤害:`state.search()` 全程持着 DB 锁,watcher 线程的索引重建也被搜索堵住。

### L6 — 练习页永远是同样 20 题

`crates/exam-app/src/ui/practice.rs:111`:`conn.prepare("SELECT id, src, question, answer, type FROM q ORDER BY src, id LIMIT ?1 OFFSET ?2")`
—— 没有 `ORDER BY`,也没有 `OFFSET`。行序是 SQLite 随便给的,**每次会话都一样**,
而且用户永远练不到第 21 题往后。

### L6b — 映射失败的行被静默丢弃

`crates/exam-app/src/ui/practice.rs:85` 提到的 `rs.filter_map(|r| r.ok()).collect()` —— 列读不出来的行(例如 `question` 是 NULL)
被直接丢掉,用户只看到"题变少了",没有任何提示。

### L6c — 错题本写入错误被丢弃

`crates/exam-app/src/ui/practice.rs:353` 的 `let _ = state.wrong_book.add(...)` —— 判了分,但写失败时题目**没进错题本**,UI 也不提示。

---

## 修法

- **M4a**:新增 `SearchExecutor`(`crates/exam-app/src/ui/common.rs:42`)—— 后台 OS 线程 + `mpsc` 任务队列 + **防抖窗口**(生产 250ms),
  查询跑在后台线程,结果经 `oneshot` 回 UI 线程(`signal` 只能在 UI 线程写,同
  `ui/settings.rs` 已有的"重建索引"模式)。**代际号**:每次输入 +1,回填前先比对,
  过期结果直接丢弃;被更新请求取代的旧请求其发送端被 drop → 接收端拿到"作废"。
- **L6**:改为按 `(src, id)` **排序** + 窗口起点 `offset`,并提供"下一组"按钮走到末尾绕回 0
  → 整个题库都能练到,且每组起点由种子决定,不再是固定前 20 题。
- **L6b**:读不出来的行**不丢** —— 失败行数 + 首条原因带回 UI,显示"⚠ N 行读取失败"。
- **L6c**:写失败接到消息里,答题反馈显示"错题本写入失败:<原因>"。

---

## 验收(实跑)

```
$ /usr/local/bin/cargo test --locked --workspace
   exam-app 59 passed
   → 241 passed / 0 failed / 2 ignored
$ /usr/local/bin/cargo clippy --workspace --all-targets -- -D warnings
   → exit 0
```

新增测试(exam-app 内):

- `query_runs_off_the_calling_thread` —— 断言查询线程 id ≠ 调用方线程 id;
- `rapid_submissions_collapse_into_one_query` —— 连击 5 次只真的查 1 次;
- `superseded_request_is_cancelled` —— 被取代的请求拿到"作废",不回填过期结果;
- `ask_page_contains_search_box` / `cards_page_contains_search_box_and_hint` / SSR 渲染断言。

### 中断残留(集成方修的)

> 行号对应当前集成分支:`ui/common.rs:42`(`SearchExecutor`)、
> `ui/practice.rs:111`(有序 + 带偏移的批量查询)、`ui/practice.rs:353`(错题本写入错误不再丢弃)。

合并不是秒过的 —— agent 停在 practice 页做一半,留下三处编译错误:

1. `PracticeUi` 的 `total` / `offset` 是 `Signal` **字段**,而调用点写成方法调用
   (`ui.total()`)。Rust 里 `ui.total()` 是"调 `PracticeUi` 的 `total` 方法",
   不是"调用 `total` 字段"。补了 `impl PracticeUi { fn total(&self) -> usize { … } }` 访问器。
2. `ui.questions.set(...)` 需要 `mut ui`(参数与局部绑定各一处)。
3. 测试里 `out.as_deref()` —— `out` 是 `Option<Result<String,String>>`,
   `as_deref` 要求 `T: Deref`,`Result` 不满足 → 编译错。

### 顺带修掉的一个真 bug:`recv_blocking` 分不清"还没好"和"被作废"

`futures_channel::oneshot` 只有两个终态(值 / 取消),**`try_recv` 在"值还没到"时
同样返回 `Err(Canceled)`**。原 `recv_blocking` 把它当成"接收端已取消"立刻返回,
于是防抖/作废三个用例全部误判。

改成**直接 poll Future**:`Poll::Pending` = 还没到(继续等),`Poll::Ready(Err(_))` =
发送端被丢弃(= 请求作废),`Poll::Ready(Ok(v))` = 拿到值。

> 这条本身就是"已 codified 但不可用"的又一例:测试写好了、断言也合理,
> 但底层信号语义被误解,三个用例一起红。

---

## 未修(留待下轮)

本 ticket 原计划还有两项,因 agent 会话被配额中断**未做**:

- **N1**:`ui/shell.rs:32` 在 `onclick` 闭包里调 `use_navigator()` —— 这是 **hook**,
  而 `router.rs:68` 的写法(组件渲染期调用)才是本仓约定。`use_navigator` 全仓只出现在
  这两处,`shell.rs` 是唯一违反约定的一处。**未能构造出可复现的失败**,故按
  "不修没证伪的东西"留待下轮。
- **N2**:`ui/wrong.rs` 的「全部清空」**无二次确认**,且 `clear()` 返回值被丢弃。
  依赖 `WrongBookStore::clear` 改返回 `Result`(跨文件 API 变更),留待下轮。
- 另:`WrongBookStore::recovered_from_corrupt()` 已在 H3 里加好,但 `ui/wrong.rs`
  还没有把它显示出来 —— 损坏通知目前**只在日志里**,用户看不到。
