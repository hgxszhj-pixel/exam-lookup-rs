# R-056 — app 的测试会碰到**用户的真实数据目录**

**轮次**:2026-11-24 通读全项目轮(U1 的线索,集成方自己查完并修掉)
**集成分支**:`audit-2026-11-24`
**改动文件**:`crates/exam-app/src/{state,wrongbook}.rs`、`crates/exam-app/src/ui/{wrong,test_support}.rs`、
`crates/exam-app/src/app.rs`、`crates/exam-app/src/ui/settings.rs`、`crates/exam-engine/Cargo.toml`

---

## 1. 缺陷

`AppState::bootstrap_from()` 无条件用**默认路径**加载错题本:

```rust
// crates/exam-app/src/wrongbook.rs
fn wrong_book_path() -> PathBuf {
    if let Some(dir) = dirs::data_dir() {
        dir.join("exam-lookup-rs").join("wrong.json")   // ← 不可重定向
    } else { ... }
}
```

而 `WrongBookStore::load_from()` 在文件**损坏**时会走 `park_corrupt()`:

```rust
fn park_corrupt(path: &Path) -> std::io::Result<PathBuf> {
    let dest = free_backup_path(path)?;
    std::fs::rename(path, &dest)?;      // ← 把用户的真实文件改名
    Ok(dest)
}
```

**每一个 app 测试都调 `bootstrap_from`**(经 `fixture_state()` / `test_state()`),
所以:**在真实错题本恰好损坏的机器上,`cargo test -p exam-app` 会把用户那份
`~/Library/Application Support/exam-lookup-rs/wrong.json` 改名成 `.corrupt` 备份。**

今天没出事,只因为这台机器的 `wrong.json` 恰好是好的(`{"entries": []}`)——
**那是运气,不是设计。**

而 `state.rs` 里那个 helper 的注释写着:

> 造一个**不碰用户真实数据**的 AppState(临时目录 + 临时 db)。

这句话当时是**假的** —— 它只重定向了 `data_root` 和 `db_path`,错题本照旧走真实路径。

实测(修之前):`cargo test -p exam-app` 之后用户的 `wrong.json` / `settings.json`
内容与 mtime 都没变 —— 因为文件是好的。**危险只在文件损坏时显形**,而那正是
「用户最需要保住历史」的时刻。

## 2. 修法

### 2.1 错题本路径变成 `AppSettings` 的一个字段

```rust
pub struct AppSettings {
    pub theme: Theme,
    pub data_root: PathBuf,
    pub db_path: PathBuf,
    /// 错题本文件在哪;`None` = 用应用数据目录下的默认位置
    pub wrong_book_path: Option<PathBuf>,
    pub auto_rebuild: bool,
}
```

和 `data_root` / `db_path` 同一类:都是「东西放哪」。
`bootstrap_from` 认它;`None` 时行为与旧实现**完全一样**(应用数据目录下的默认位置)。

**不落盘**(`settings.json` 不存这一项)—— 它是每次启动的覆盖,主要给测试用。

### 2.2 测试 fixture 指向临时目录

`state.rs` 的 `test_state()` 与 `ui/test_support.rs` 的 `fixture_with()` 都指向
临时目录里的 `wrong.json`。

### 2.3 「保存设置」不能把它重置掉

`ui/settings.rs` 的保存按钮从表单字段重建 `AppSettings` —— 错题本路径**不在表单里**,
所以必须从当前设置**带过去**,否则点一次「保存」就把它悄悄重置成默认位置。

### 2.4 顺带把 R-024 承诺但没做的「损坏通知」补上

R-024(错题本原子写)承诺「损坏时原始字节存证 + 报警」,但 `recovered_from_corrupt()`
只进了**日志**,用户看不到 —— 用户只会看到一本空的错题本,以为历史凭空消失。
clippy 把它报成 `never used`(生产构建里确实没人调)。

现在 `ui/wrong.rs` 在页面顶部显示一条通知:「检测到错题本文件损坏 —— 原始数据已保存在
`<path>`;历史条目需手动从该文件恢复。」

## 3. 验收

**两条新测试**:

1. `test_state_uses_a_temp_wrong_book_not_the_users_real_one` ——
   断言 fixture 的错题本路径**落在临时目录里**。
2. `corrupt_wrong_book_is_parked_at_the_given_path` ——
   给一个损坏的文件,断言它被挪成 `.corrupt` 备份,**且备份落在临时目录里**
   (挪的是给的那个路径,不是用户的真实文件)。
3. `wrong_page_shows_the_corrupt_backup_notice` ——
   SSR 渲染错题本页,断言**损坏通知显示出来了**,且给出了备份文件位置。

**实跑**:

```
cargo test --locked --workspace
   exam-app 84 → 87 passed(+3)
   exam-cli 13 · exam-engine 202
   → 301 passed / 0 failed / 0 ignored
cargo clippy --workspace --all-targets -- -D warnings → exit 0
cargo fmt --all -- --check → exit 0
```

修完之后,跑测试**不会**再读用户的 `wrong.json`,更不会在它损坏时把它改名。

## 4. 顺带

- `crates/exam-engine/Cargo.toml` 去掉未使用的 `anyhow`(engine 用的是 `thiserror`
  的类型化错误;`anyhow` 是应用层的 crate)。
- 「保存设置」现在会**带着**错题本路径走,不会重置。

## 5. 说明

- 这个缺陷**今天不会发作**(用户的文件是好的),但它发作的时机恰好是
  「用户最需要保住历史」的时刻 —— 那正是「静默丢数据」最不可接受的时刻。
- 没有用环境变量做重定向:环境变量是**进程全局**的,并行跑测试时会互相串。
  显式传路径没有这个问题。
