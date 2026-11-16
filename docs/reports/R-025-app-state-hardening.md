# R-025 — app 侧状态硬化(H4 + 一组 LOW)

**日期**:2026-11-16 · **来源**:审计 `docs/reports/2026-11-13-lot-map-research-and-code-audit.md` §2.4
**票号**:T14 / T10(计划文件 `docs/plans/2026-11-13-blind-spot-hunt.md`)
**改动文件**:`crates/exam-app/src/state.rs`(单文件)

> **来源说明(诚实记录)**:本 ticket 的实现由一个 subagent 完成,但它的会话在收尾前
> 被 **API 配额耗尽(429)** 中断。集成方从它的工作树里**抢救出未提交的改动**,
> 补完了中断处,并**独立重跑全部验收命令**。下文「红」那一节的输出是该 agent 自报的
> 红阶段 transcript;「绿」那一节的输出是集成方在合并后的集成分支上**实跑**的。

---

## 缺陷

### H4(High)— watcher 线程"复活",旧目录数据覆盖新索引

`crates/exam-app/src/state.rs` 的 `watcher_consumer_loop(state, watcher, enabled, data_root, db_path)`
持有的是 `AppState.watcher_enabled` 这个 **共享** `Arc<AtomicBool>` 的 clone。

- `stop_watcher()` 把共享 flag 置 `false`;
- `ensure_watcher()` 又把**同一个** flag 置回 `true`;
- 旧线程持有同一个 flag 的 clone → 它**看不到 false**,继续跑;
- 旧线程用的是**启动时快照**的 `data_root` / `db_path`(源码注释自己写明"snapshot 启动时的路径")。

**场景**:用户在 Settings 改 `data_root`(db_path 不变)→ `sync_watcher(true)` = stop + ensure →
旧线程仍监听**旧目录**,却用旧快照重建**同一个 db_path** → **新索引被旧目录的数据覆盖**。
`stop_watcher()` 只把 JoinHandle 从 slot 里 drop(线程 detach),从不等它退出。

### L8 — 用字符串相等决定控制流

```rust
Err(e) if e == "已有重建在进行" => { /* skip */ }
```
控制流依赖匹配错误**文案**。改一个措辞,就静默把"跳过"变成"重建失败"。

### L1 — 硬编码绝对路径 + 相对 db 路径

`default_data_root()` 硬编码 `/Users/hgxszhj/x_videos-dowloads/exam-lookup`;
`default_db_path()` 是相对路径 `"questions.db"`。从 macOS `.app` bundle 启动时 CWD=`/`,
于是 db 路径解析成 `/questions.db` → 写不进去。

### L2 — 设置读取失败静默回落,并在下次保存时覆盖用户配置

`load_settings()` 对读失败与解析失败一律 `.ok()` → `AppSettings::default()`。
结合 L1,截断的 `settings.json` 会静默回落到**开发者专属路径**;而用户下一次点"保存",
就把这份回落值**写回**用户真实配置 —— 用户的设置被默认值顶掉,且全程无提示。

### 附带清理

- `DbStatus` 没有 `Loading` 态(UI 无法表达"加载中");
- `state.rs` 里有 8 处 `#[allow(dead_code)]`,注释写着"Step 3 SettingsPage 调" ——
  而 Step 3 早已做完、SettingsPage 确实在调。过期抑制器既藏死代码、也藏真实用法。

---

## 修法

| 缺陷 | 修法 |
|---|---|
| H4 | `crates/exam-app/src/state.rs:453`(`ensure_watcher`)/ `:500`(`stop_watcher`)/ `:386`(`watcher_consumer_loop`)—— 每个 watcher 线程持有**自己的**停止信号,不再共用 `AppState.watcher_enabled`;`stop` 后旧线程**可验证地**退出(`is_some` 的 slot 判断不够 —— 见新增测试) |
| L8 | `crates/exam-app/src/state.rs:558`(`RebuildError` 枚举)+ `:375`(`rebuild_index`)—— 字符串相等 → **类型化错误枚举**,控制流不再依赖文案 |
| L1 | `crates/exam-app/src/state.rs:91`(`default_data_root`)/ `:95`(`default_db_path`)—— 默认 data_root 可被配置覆盖;默认 db_path 落到 app 自己的配置/数据目录(不再是相对 CWD) |
| L2 | `crates/exam-app/src/state.rs:704`(`load_settings`)/ `:709`(`load_settings_at`)—— 区分"文件不存在"与"读/解析失败";失败不得被写回覆盖用户真实配置 |
| — | `crates/exam-app/src/state.rs:150`(`DbStatus`)—— 补 `Loading` 态;逐条清理过期 `#[allow(dead_code)]`(用了就删抑制器,没用就删代码) |
| **回归**(集成时修回) | `crates/exam-app/src/state.rs:255` —— 实现过程中把原本会传播的 `create_dir_all(...)?` 换成了 `let _ = ...`(静默吞错,违反 `coding-style.md`)。集成时改回 `tracing::warn!`,保住"建目录失败"这个信号本身 |

---

## 验收(实跑)

集成方在集成分支上实跑:

```
$ /usr/local/bin/cargo test --locked --workspace
   exam-app    59 passed  (修复前 26,+33 累计)
   cli_integration 10 passed
   exam-engine 172 passed / 2 ignored
   exam-cli    0 passed
   → 241 passed / 0 failed / 2 ignored

$ /usr/local/bin/cargo clippy --workspace --all-targets -- -D warnings
   → exit 0,0 lint findings
```

新增测试(exam-app 26 → 33,本 ticket +7):

- 改错误文案不再能改变控制流(类型化错误的匹配不依赖字面量);
- `stop` + `ensure`(`sync_watcher(true)` 路径)之后,旧线程**确实退出** ——
  断言的是旧线程自己的停止标志 / 线程已 join,而**不是**"slot 是 None"
  (旧实现的 watcher 测试只断言 slot 状态,所以 H4 能隐形);
- 损坏的 `settings.json` 不会被下一次保存覆盖。

---

## 未修 / 留待下轮

- `AppState::conn()` 仍把原始 `MutexGuard` 交出去,调用方全程持锁(UI 线程会挡住 watcher 重建)。
- `state.rs` 与 `wrongbook.rs` 的 `WrongBookStore::remove` / `clear` 仍返回 `()`,写失败只能进日志,
  UI 无法弹提示 —— 改返回类型是跨文件 API 变更,留给下轮。
