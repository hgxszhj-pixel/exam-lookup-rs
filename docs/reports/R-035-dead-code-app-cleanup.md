# R-035 — app crate 死代码清理

**轮次**:2026-11-20 通读全项目轮(T22a)
**集成分支**:`audit-2026-11-20`
**审计来源**:`docs/plans/2026-11-20-full-project-audit.md` §2.2「死代码 / 必要性分片」

## 1. 问题

`exam-app` 是 **binary crate**,所以它的 `pub` 项没有「对外 API」语义 —— 但 clippy 的
`dead_code` lint 对 binary crate 的 `pub` 项同样不报(它只报私有未用项),于是这些死代码
一直静默躺在树里。审计方用「先定位定义、再全仓 grep 使用点」的方式逐个确认:

| ID | 位置 | 死因 | 证据 |
|---|---|---|---|
| DC-01 | `crates/exam-app/src/state.rs:335` | `AppState::with_conn` 无任何调用方 | 全仓 grep 仅命中定义处 |
| DC-02 | `crates/exam-app/src/state.rs:206` | `loading: Arc<AtomicBool>` **只写不读** —— 写点在 `rebuild_index`(385/387),唯一读方法 `is_loading`(359) 无调用方 | grep `is_loading` 仅命中定义 |
| DC-03 | `crates/exam-app/src/wrongbook.rs:149,157` | `WrongBookStore::len` → `is_empty` 死链,两者都无调用方 | 全仓 grep 仅命中定义 |
| DC-04 | `crates/exam-app/src/app.rs:101` | `use AppState as _;` 是无效导入(`AppState` 已在 11 行被使用) | 读代码确认 |
| DU-02 | `crates/exam-app/src/state.rs:15` | app 自带一份 `now_secs()`,而 engine 已导出同一份(`crates/exam-engine/src/cache.rs:82`),CLI 用的就是 engine 那份 | 两份实现逐行比对,语义相同 |

## 2. 改动

| 文件 | 改动 |
|---|---|
| `crates/exam-app/src/app.rs` | 删掉 `use AppState as _;` |
| `crates/exam-app/src/state.rs` | 删掉本地 `now_secs()`(改用 `exam_engine::now_secs`)· 删掉 `loading` 字段 / `is_loading()` / 两处写点 / 构造处的初始化 · 删掉 `with_conn` · 同步更新 `DbStatus` 的文档注释:说明「加载中」曾用 `loading` 标志表达,但该标志**只写不读**,现已删除,当前 `DbStatus` 没有「加载中」状态 |
| `crates/exam-app/src/wrongbook.rs` | 改用 `exam_engine::now_secs()` · 删掉死链 `len()` / `is_empty()` |

**行为不变**:删的都是无人调用的项;`now_secs` 两份实现语义相同(都是「Unix 秒,取不到就 0」)。

## 3. 验收

```bash
cargo clippy --workspace --all-targets -- -D warnings   # exit 0,0 warning
cargo test  --locked --workspace                          # 全绿,测试数不变(248)
```

`cargo fmt --all -- --check` 同样通过(本分支已是 fmt-clean,本次改动未引入新格式差异)。

## 4. 为什么这些以前没被 clippy 抓到

clippy 的 `dead_code` lint 对 **binary crate** 里的 `pub` 项不生效 —— 它假设 `pub` 就是
可达的。这条经验写进 R-035:**binary crate 里的 `pub` 不是豁免,**想要死代码检查,只能靠
「定义处 + 使用点」两次 grep。
