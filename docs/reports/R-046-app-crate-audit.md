# R-046 — app crate 审计(2026-11-20 通读全项目轮的第 5 个分片)

**轮次**:2026-11-20 通读全项目轮
**集成分支**:`audit-2026-11-20`
**切片**:`crates/exam-app/src/{main.rs, app.rs, router.rs, state.rs, wrongbook.rs, atomic_write.rs}` + `ui/{shell,ask,practice,cards,wrong,settings,common,mod}.rs`

## 0. 这个切片是怎么做的(诚实说明)

这个分片本该由一个审计 subagent 完成。它**三次**被环境打断:
第一次 API 配额 429,后两次是 shell 的 auto-mode 安全检查起不来(agent 被直接停掉)。
第三次它已经跑完主要阅读、正准备写笔记时被杀 —— **没留下任何笔记**。

于是这一轮的分片**由主会话自己读代码完成**。覆盖面比 subagent 版本窄(没有穷举每一处),
但重点区域(`state.rs` 的锁与 watcher、`atomic_write.rs`、`ui/common.rs`、`ui/practice.rs` 的判题)
都亲自读过并逐条核对过。下面每条结论都标了依据。

## 1. 结论:没有找到值得动手的缺陷

| 检查 | 结果 |
|---|---|
| 生产代码里的 `unwrap()` / `expect()` | **0 处**(把 `#[cfg(test)]` 之后的部分全部剔掉再 grep)—— 一个都没有 |
| 被吞掉的 `Result` | **1 处**:`state.rs:49` 主题 JS 的 `let _ = eval(&script)`(见下) |
| 锁顺序 / 死锁 | `rebuild_index` 用 `rebuild_lock.try_lock()`(不阻塞 UI);`rebuild_and_swap` 只在换连接那一刻持 `db` 锁,建库全程用**独立连接**;`stop_watcher` **先释放锁再 join**(注释明说「持锁等线程会挡住 ensure_watcher」)—— 顺序自洽 |
| watcher 代际 | 每代独有 stop 标志(H4),`ensure_watcher` 全程持锁直到 slot 填好(旧实现的 double-spawn 竞态已修) |
| 原子写 | `atomic_write.rs`:`create_new` → `write_all` → `sync_all` → `rename` → 目录 fsync,失败清临时文件;4 条测试,其中一条用 **inode 变了**证明「换目录项而不是原地截断」 |
| 搜索执行器 | `ui/common.rs` 的 `SearchExecutor`:防抖 + 后台线程 + 请求作废,3 条**可执行**测试分别钉住「不在 UI 线程跑」「连击 5 次只查 1 次」「被取代的请求作废不回填过期结果」 |

**没有发现**:死锁、UI 线程阻塞、状态与磁盘失步、判题误判、原子写丢数据、watcher 泄漏或复活。

## 2. 两条次要观察(未修,价值不足以动代码)

| # | 观察 | 为什么没修 |
|---|---|---|
| 1 | `state.rs:49` 的 `let _ = dioxus::document::eval(&script)` 把 JS 执行结果丢掉 —— 主题脚本若执行失败(脚本非法/文档未就绪),主题会**静默不生效**,用户看不到任何提示 | 只是 UI 反馈缺失,不是数据丢失;且 `dioxus::document::eval` 在桌面端的失败路径本身不易构造复现。**按「不修没证伪的东西」留着** |
| 2 | `SearchExecutor` 的工作线程靠「所有 sender 都 drop」才退出(`Err(Disconnected) => return`)。若某个 `Clone` 被存进 signal 长期持有,页面卸载后线程仍在 | 只占一个睡眠中的线程,无 IO、无句柄泄漏;且 `Clone` 是手写的、调用点可控 |

## 3. 这轮没做到的

- **没有穷举**:`ui/{ask,shell,settings,cards,wrong}.rs` 只做了模式扫描(unwrap/expect、吞错、
  锁),没有逐行读;`router.rs` / `app.rs` 只确认了路由与全局 CSS 的位置。
- **UI 行为未手工验证**:本轮没有开过窗口做手工烟测(前一轮 R-016 做过一次 GUI 手工烟测并留了记录)。
  `dioxus-ssr` 的结构化 render 测试能挡住「渲染崩了」,挡不住「交互不对」。
