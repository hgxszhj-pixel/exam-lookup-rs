# R-053 — engine 错误类型化 + bank 过滤 SQL 片段归一

**轮次**:2026-11-24 通读全项目轮(U4)
**集成分支**:`audit-2026-11-24`
**改动文件**:`crates/exam-engine/src/{error,index,scheduler,search}.rs`
+ 新增 `crates/exam-engine/examples/search_golden.rs`(结果集快照工具)

---

## 1. 改之前

上一轮 code review(Standards 轴)留下两条:

- **§5.2 第 14 条**:`EngineError::other(format!(...))` 拍平了约 **95 处**错误类型,
  只有 10 处用了 `from_source`。
- **§5.2b 第 18 条**:bank 过滤 SQL `AND (? IS NULL OR src = ?)` 有 **5 处同款**
  (`search.rs:145,190,218,274,303`,其中 3 处是 2026-11-20 那轮 E-01/E-02 修的)。

**为什么重复片段是隐患**:2026-11-20 那轮给其中 3 处补上 bank 过滤,剩下 2 处在更早的
轮次才补上 —— **各写各的,正是它们漂移的成因**。

**为什么 `other(format!(...))` 是隐患**:`format!` 那一步就把类型拍平了,
`source()` 永远是 `None`,`downcast_ref::<rusqlite::Error>()` 永远返回 `None`。
调用方没法按错误类型分支处理,只能去匹配文案。

## 2. 改之后

### 2.1 错误类型化

`EngineError` 已有 `WithSource { msg, source }` 变体与 `from_source(msg, source)` 构造器
(2026-11-16 那轮加的)。本轮把**能保住类型**的站点全部改过去:

| 文件 | 转换处数 |
|---|---|
| `index.rs` | 67 |
| `search.rs` | 23 |
| `error.rs` | 4 |
| **合计** | **94** |

**保留 `other()` 的 4 处真实代码点**(刻意保留,理由写进注释):

1. `index.rs` —— 「0 个 bank 入库,N 个文件加载失败(首个:…)」:
   消息由**多个**错误聚合而成,没有单一的 source 可挂。
2. `search.rs` ×2 —— 「query too long: N bytes (cap M)」:
   入参校验失败,没有底层错误。
3. `scheduler.rs` —— 缓存锁中毒:`PoisonError<MutexGuard<Option<Connection>>>` **不是 `Send`**
   (载荷是那个被污染的 `MutexGuard`,而 `MutexGuard` 不是 `Send`),
   塞不进 `dyn Error + Send + Sync`;而且把整条 DB 连接锁在错误里也不是好主意。
   → 只留可读描述。

### 2.2 bank 过滤片段归一

```rust
fn bank_filter_clause(src_col: &str) -> String {
    format!("(? IS NULL OR {src_col} = ?)")
}

fn bank_filter_params(bank: Option<&str>) -> (Option<&str>, Option<&str>) {
    (bank, bank)
}
```

**为什么占位符与绑定值要分成两个函数**:片段里有 **2 个** `?`,
所以必须绑 **2 个** 值。少绑一个会直接变成 SQLite 的「参数个数不匹配」错误,
但如果没人知道片段里有几个 `?`,这种错很难查。
分成两个函数后,「片段里有几个占位符」和「绑几个值」在**同一个地方**改。

`src_col` 是**带表限定**的列名(`q.src` / `card.src`):JOIN 查询里不限定会歧义。

## 3. 怎么证明「结果集没变」

新增 `crates/exam-engine/examples/search_golden.rs`:建索引 + 跑一组
「查询 × bank 过滤」矩阵,打印**确定性**的结果集快照。

```bash
cargo run -p exam-engine --example search_golden -- <data_root> <db_path>
```

实测(真实语料 1768 题 / 1278 卡片,15 组查询):

```
改前 11,295 行
改后 11,295 行
diff → 空
```

**✅ 结果集逐字节一致**。

> 这个工具留成了正式 example(不再是临时文件):下次再动检索实现,
> 同样的证明方式现成可用 —— 2026-11-16 那轮抽 bank 过滤片段时就是靠它证的。

## 4. 验收

```
cargo test --locked --workspace
   exam-engine 197 → 202 passed(+5:downcast 可恢复的用例 / SQL 片段行为用例)
   exam-app 71 · exam-cli 13(未动)
   → 全绿,0 failed / 0 ignored
cargo clippy --workspace --all-targets -- -D warnings → exit 0
cargo fmt --all -- --check → exit 0
```

## 5. 说明

- **错误消息可能变**:原来 `format!("...: {e}")` 把类型名也拍进消息里,
  现在消息只剩上下文,类型在 `source()` 里。`Display` 的**措辞**可能与之前不同,
  但**控制流与信息量都没变**(类型信息反而更多了)。
- 本轮**没有**动检索的语义、排序、缓存策略。
