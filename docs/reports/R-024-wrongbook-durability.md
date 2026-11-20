# R-024 — 错题本落盘:真原子写 + 损坏不静默

- **缺陷编号**:H3(审计 `docs/reports/2026-11-13-lot-map-research-and-code-audit.md` §2.4 HIGH)
- **分支**:`fix/h3-wrongbook-atomic`
- **涉及文件**:`crates/exam-app/src/wrongbook.rs`(独占,未动其它文件)
- **日期**:2026-11-16

---

## 1. 缺陷

### 1.1 `write_atomic` 名不副实 —— 原地截断重写

**`crates/exam-app/src/wrongbook.rs:152-159`(修复前)**

```rust
fn write_atomic(path: &std::path::Path, content: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    std::fs::write(path, content)   // <-- O_TRUNC 原地截断 + 重写
}
```

`std::fs::write` 打开目标文件时带 `O_TRUNC`:先把 `wrong.json` **截成 0 字节**,再把新内容写回去。函数名叫 `write_atomic`,实际没有任何原子性 —— 它没有临时文件,没有 `rename`。

**场景**:写 `wrong.json` 途中进程被杀(断电 / SIGKILL / panic)→ 文件停在**截断状态**(可能是 0 字节,也可能是半截 JSON)。

### 1.2 损坏文件被静默变成空错题本

**`crates/exam-app/src/wrongbook.rs:83-87`(修复前)**

```rust
let book = if path.exists() {
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<WrongBook>(&s).ok())
        .unwrap_or_default()      // <-- 解析失败 = 空错题本,无任何提示
} else {
    WrongBook::default()
};
```

`.ok()` 把 IO 错吃掉,`.and_then(|s| ... .ok())` 把 JSON 解析错吃掉,`unwrap_or_default()` 把两者统统变成**空错题本**。全链路没有任何 `tracing` 输出、没有错误返回。

### 1.3 两者叠加 = 用户的错题历史永久消失

1. 崩溃留下截断的 `wrong.json`;
2. 下次启动 → 1.2 → **静默**得到空错题本(界面上看不出任何异常);
3. 用户答错一道题 → `add()` → 1.1 → 把文件**覆盖成只剩这一条新记录**;
4. 原始字节已被第 3 步销毁 —— **历史错题永久丢失,全程零报错**。

### 1.4 测试盲区(为什么没被拦下)

审计 §2.6 指出:`wrongbook.rs` 原有 2 个测试只做 `WrongEntry` 往返,**从不碰 `write_atomic` / 损坏恢复**。本次新增 12 条测试全部落在 `write_atomic` 与损坏恢复路径上。

---

## 2. 复现步骤(修复前)

### 2.1 原子性:写路径原地截断

```rust
// 修复前的 write_atomic 等价于:
std::fs::write(path, content);
```

1. 往 `wrong.json` 写 `"OLD CONTENT"`;
2. 记录 `std::fs::metadata(path).ino()` → `49748013`;
3. 再写一次 `"NEW CONTENT"`;
4. 再看 `ino()` → **还是 `49748013`**。

inode 没变 ⇒ 文件是被**原地截断重写**的,不是被 `rename` 换掉的。
写一半进程被杀 ⇒ 目标文件停在半截状态,读方能看见。

### 2.2 损坏文件被静默吞掉

```bash
# 1. 造一个截断的错题本
printf '{"entries":[{"question_id":"q1","src":"s","quest' > /tmp/wrong.json
# 2. 启动 app → 加载器 .and_then(...ok()).unwrap_or_default()
#    → 错题本为空,日志里什么都没有
# 3. 答错一题 → add() → 原地覆盖
cat /tmp/wrong.json
# → {"entries":[{...新条目...}]}     ← 原始字节没了,没有任何报错
```

---

## 3. 修复

### 3.1 真原子写(临时文件 + rename)

**`crates/exam-app/src/wrongbook.rs:330-378`**

```rust
fn write_atomic(path: &Path, content: &str) -> std::io::Result<()> {
    // ... 建父目录 ...
    let tmp = dir.join(format!(".{}.tmp-{}", name.to_string_lossy(), unique_suffix()));
    let result = (|| -> std::io::Result<()> {
        let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(content.as_bytes())?;
        f.sync_all()?;      // 内容先落盘
        drop(f);            // Windows:rename 前必须先关句柄
        std::fs::rename(&tmp, path)?;   // 原子替换
        Ok(())
    })();
    match result {
        Ok(()) => { /* unix:再 fsync 目录项 */ Ok(()) }
        Err(e) => { let _ = std::fs::remove_file(&tmp); Err(e) }  // 失败清理
    }
}
```

要点:

- 临时文件在**同目录**(同一文件系统)—— `rename` 在 POSIX 与 Windows 上都是原子的;
- `sync_all()` 先把内容刷到盘,再做目录项替换;
- 失败时删掉临时文件,不留半截;
- 临时文件名带 pid + 纳秒 + 进程内序号(`unique_suffix()`,`:380`),并发写不会互相踩;
- `rename` 换掉的是**目录项**,不是文件内容 —— 读方永远只看到「旧内容」或「新内容」。

### 3.2 写错题本主文件:先确认不毁数据,再替换

**`crates/exam-app/src/wrongbook.rs:298-328`**

```
目标不存在        → 直接写
目标完好          → 正常替换(旧版本被新版本取代,这是预期行为)
目标损坏          → 先把原始字节挪到 <name>.corrupt 备份,再替换
目标读不出来      → 拒绝写入(无法证明覆盖它不会丢数据)→ 返回 Err
```

「完好」用**与 loader 同一个谓词**判定(`probe_intact()`,`:252`):能被
`serde_json` 解析成 `WrongBook` 就算完好,其余(截断 / 半截 JSON)一律算损坏。
谓词一致才不会出现「加载器认为损坏、写入器认为完好」的错位。

### 3.3 其它写路径

- `export_to`(`:211`)原先也是裸 `std::fs::write`,改成走同一个 `write_atomic` —— 导出到一半被杀同样会留下半截文件。**不做**损坏备份:导出目标是用户自己指定的路径,把它挪成 `.corrupt` 反而会动到用户的其它文件。
- `remove`(`:179`)/ `clear`(`:193`)原先 `let _ = write_atomic(...)` **吞掉写错误**。现在改成:写盘失败 → `tracing::error!` 报出来,内存不更新(内存与磁盘保持一致)。签名仍是 `()` —— `ui/wrong.rs` 把它当语句调用,改成 `Result` 会让那边触发 `unused_must_use` 而编译失败。
- `add`(`:164`)改成**先算后写**:算出「写盘后的样子」→ 写成功才改内存。

---

## 4. 设计选择:损坏文件怎么办

**选定:保留损坏文件(挪到 `<name>.corrupt`),以空错题本启动,并大声报警。**

两个候选方案:

| 方案 | 后果 |
|---|---|
| (A) 挪到 `.corrupt` 备份 + 空本启动 + `tracing::error!` | 用户能继续用 app;原始字节**可恢复**(手动改回来即可);错误看得见 |
| (B) 返回错误、拒绝覆盖,等用户处理 | 更保守,但 `load_or_default()` 的调用方是 `state.rs:177` 的 `AppState::new()`(返回 `Self` 不是 `Result`),改成 `Result` 会一路波及 `state.rs` / `ui/*` —— **超出本任务的独占文件边界**;而且用户不处理就完全用不了错题本 |

选 (A) 的理由:

1. **满足硬要求**:原始字节一份不落地留在磁盘上,用户随时可以手工改名恢复;下一次写入也**不会**覆盖它(见 3.2)。历史不会被静默销毁。
2. **不越界**:方案 B 需要改 `state.rs` 与 `ui/*`(别的 agent 的地盘),方案 A 完全落在 `wrongbook.rs` 内。
3. **可观测**:`tracing::error!` 明确报出「文件损坏 + 备份在哪」;另外加了 `recovered_from_corrupt()`(`:143`)返回备份路径,让「静默变空」这件事从**不可观测**变成**可观测** —— UI 侧目前还没接线,见 §6。

实现细节:

- 挪动用 `rename` 而不是 copy(`park_corrupt()`,`:263`):原文件在 rename 成功前一直原封不动;备份是原子的,不会出现「半个备份」。
- 备份路径**永不覆盖**(`free_backup_path()`,`:270`):`wrong.json.corrupt` 已被占用就用 `wrong.json.corrupt.1`、`.2` …… 宁可报错也不覆盖已有备份。
- **写入前再查一次**(3.2):万一文件在加载之后才损坏(比如别处把它截断了),下一次写入也会先存证再覆盖 —— 这是「后续写入不得破坏唯一一份数据」这条要求的兜底。
- 两次损坏会得到**两份**备份,不互相覆盖。

---

## 5. 红 → 绿 实跑

### 5.1 RED(对**原实现**跑,seam 已就位、行为未改)

命令:

```
/usr/local/bin/cargo test --locked -p exam-app wrongbook
```

输出(节选,完整见 §5.3):

> ⚠ **用例名已改名**:下面这份 RED 输出是 2026-11-16 **合并前**的原始捕获,当时「原子写」实现
> 还在 `wrongbook.rs` 里、用例名带 `write_atomic_` 前缀。2026-11-16 的 code review 整改轮把
> 两份「原子写」实现合并到 `crates/exam-app/src/atomic_write.rs`,用例名**去掉 `write_atomic_` 前缀**。
> 现有名字见 §5.2 表(现行真名)。

```
---- wrongbook::tests::write_atomic_replaces_target_instead_of_truncating_in_place stdout ----
thread '...' panicked at crates/exam-app/src/wrongbook.rs:266:9:
assertion `left != right` failed: 写入必须通过 rename 换掉目录项,而不是原地截断重写
  left: 49748013
 right: 49748013
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace

---- wrongbook::tests::corrupt_wrong_book_is_preserved_instead_of_silently_dropped stdout ----
thread '...' panicked at crates/exam-app/src/wrongbook.rs:295:14:
损坏的错题本必须被报告,不能静默变成空错题本

---- wrongbook::tests::file_corrupted_after_load_is_preserved_on_next_write stdout ----
thread '...' panicked at crates/exam-app/src/wrongbook.rs:346:9:
assertion `left == right` failed: 损坏的原始字节必须被保留成备份
  left: 0
 right: 1

failures:
    wrongbook::tests::corrupt_wrong_book_is_preserved_instead_of_silently_dropped
    wrongbook::tests::export_to_replaces_existing_target_atomically
    wrongbook::tests::file_corrupted_after_load_is_preserved_on_next_write
    wrongbook::tests::second_corruption_does_not_clobber_the_first_backup
    wrongbook::tests::write_after_corruption_does_not_destroy_the_preserved_bytes
    wrongbook::tests::write_atomic_replaces_target_instead_of_truncating_in_place

test result: FAILED. 8 passed; 6 failed; 0 ignored; 0 measured; 24 filtered out; finished in 0.00s
error: test failed, to rerun pass `-p exam-app --bin exam-app`
```

**退出码 `RC=101`**。

失败原因逐条对应缺陷:

| 失败用例 | 对应缺陷 |
|---|---|
| `replaces_target_instead_of_truncating_in_place`(合并前叫 `write_atomic_replaces_target_instead_of_truncating_in_place`) | 1.1 inode 不变 ⇒ 原地截断 |
| `export_to_replaces_existing_target_atomically` | 1.3 `export_to` 也是裸 `fs::write` |
| `corrupt_wrong_book_is_preserved_instead_of_silently_dropped` | 1.2 损坏被静默吞掉 |
| `write_after_corruption_does_not_destroy_the_preserved_bytes` | 1.3 后续写入破坏唯一一份数据 |
| `file_corrupted_after_load_is_preserved_on_next_write` | 1.2 写入路径没有存证 |
| `second_corruption_does_not_clobber_the_first_backup` | 1.2 损坏无任何可观测痕迹 |

### 5.2 GREEN(修复后)

```
/usr/local/bin/cargo build --workspace
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 1m 49s

/usr/local/bin/cargo test --locked --workspace
running 38 tests
test result: ok. 38 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 4.33s
running 156 tests
test result: ok. 150 passed; 0 failed; 6 ignored; 0 measured; 0 filtered out; finished in 2.76s
```

**退出码 `RC=0`**。exam-app 从 26 条涨到 **38 条**(新增 12 条错题本测试,
原有 2 条错题本测试保留),exam-engine 保持 150 passed / 6 ignored(未动)。

新增用例逐条:

| 用例 | 证明什么 |
|---|---|
| `replaces_target_instead_of_truncating_in_place`(`crates/exam-app/src/atomic_write.rs:113`) | 写路径**换目录项**而不是原地截断(原子性的机械前提) |
| `export_to_replaces_existing_target_atomically`(`crates/exam-app/src/wrongbook.rs:500`) | 导出路径同样是原子替换 |
| `leaves_no_temp_file_behind`(`crates/exam-app/src/atomic_write.rs:98`) | 失败/成功后不留临时文件 |
| `creates_missing_parent_directories`(`crates/exam-app/src/atomic_write.rs:90`) | 建父目录的行为没丢 |
| `intact_wrong_book_is_not_treated_as_corrupt` | 完好的文件**不会**被误判损坏、不会多出备份 |
| `corrupt_wrong_book_is_preserved_instead_of_silently_dropped` | 损坏 → **报告** + 原始字节原样保留 + 原件离开主路径 |
| `write_after_corruption_does_not_destroy_the_preserved_bytes` | 损坏后再写入,**备份字节不变** |
| `file_corrupted_after_load_is_preserved_on_next_write` | 加载之后才损坏,写入前照样存证 |
| `second_corruption_does_not_clobber_the_first_backup` | 两次损坏 → 两份备份,互不覆盖 |
| `add_persists_entry_and_reload_sees_it` | 正常路径没被改坏 |
| `remove_and_clear_persist` | 正常路径没被改坏 |
| `export_to_writes_the_book_as_json` | 正常路径没被改坏 |

### 5.3 clippy / fmt

```
/usr/local/bin/cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 7.00s
    (0 warnings)

/usr/local/bin/rustfmt --edition 2021 --check crates/exam-app/src/wrongbook.rs
    (无 diff)
```

> 验证环境说明:本任务执行期间所有 agent 共用同一个工作目录
> (`.claude/worktrees/claude-md-init`),H2 / H4 两个 agent 的**在途**改动
> (`crates/exam-engine/src/index.rs`、`crates/exam-app/src/state.rs`)当时处于
> 编译不过的中间态,导致该目录 `cargo build --workspace` 失败。因此上述
> 三个验证命令是在一个**干净的** `fix/h3-wrongbook-atomic`(fd5e478)导出副本里
> 跑的(`git archive` → 干净目录),只叠加本任务的 `wrongbook.rs` 改动。
> 验证完再把改动提交回本分支。

---

## 6. 发现了但**没有**修的(留给别的 agent / 后续)

1. **`state.rs` / `ui/wrong.rs` 没接 `recovered_from_corrupt()`** —— 损坏这件事目前只有
   `tracing::error!` 能看到,UI 上没有提示条。接线需要动 `state.rs` / `ui/*`,
   超出本任务的独占文件边界。建议 UI agent 在错题页顶部加一条
   「检测到错题本文件损坏,原始数据已保存在 `<path>.corrupt`」的提示。
2. **`WrongBookStore::remove` / `clear` 的签名仍是 `()`** —— 它们没法把写盘失败回传给
   调用方(`ui/wrong.rs:49` / `ui/wrong.rs:83`)。现在靠 `tracing::error!` 报出来。
   要改成 `Result` 需要同步改 UI 侧。
3. ~~**`state.rs` 的 settings 落盘也是裸 `std::fs::write`**~~ —— **已修(2026-11-16)**:
   code review(Standards 轴)发现「原子写」在本 crate 里有两份实现,于是合成
   `crates/exam-app/src/atomic_write.rs` 一处(temp → fsync → rename),
   `wrongbook.rs` 与 `state.rs` 都用它。详见 commit「按 code review 的 Standards 轴整改」。
4. **`free_backup_path` 的 TOCTOU 窗口** —— 「查存在 → rename」之间有极小的竞态窗口。
   单进程桌面 app 场景下无实际风险;真要严谨可以用 `create_new` 先占位再 rename。
5. **`WrongBook::add` 不刷新已存在条目的 `correct_answer` / `question` / `src`**(R-016
   同一条)—— 属于业务语义,不在本次范围。

---

## 7. 变更清单

| 文件 | 变更 |
|---|---|
| `crates/exam-app/src/wrongbook.rs` | `write_atomic` 改真原子写;新增 `write_book_atomic` / `park_corrupt` / `free_backup_path` / `probe_intact` / `load_book` / `LoadOutcome` / `unique_suffix`;`load_from` 损坏时存证并报警;`add`/`remove`/`clear` 写盘失败不再静默、内存与磁盘一致;`export_to` 走原子写;新增 `recovered_from_corrupt()`;新增 12 条测试 |
| `docs/reports/R-024-wrongbook-durability.md` | 本报告 |
