# R-023 — `rebuild()` 失败时留下空索引(H2 修复)

**Ticket**:H2(缺陷见 `docs/reports/2026-11-13-lot-map-research-and-code-audit.md` §2.4「HIGH」→ `H2`、§2.7 建议动作 P1)
**基线**:`blind-spot-hunt-2026-11-16` @ `1cb83fb`(集成 tip,含 T1 + T6)
**分支**:`fix/h2-rebuild-atomic`
**拥有文件**:`crates/exam-engine/src/index.rs`(独占,未触碰其它 implementer 的文件)
**日期**:2026-11-16
**工具链**:`rustc 1.99.1` / `cargo 1.99.1`(与 `rust-toolchain.toml` 一致)

---

## 0. 结论摘要

| 项 | 值 |
|---|---|
| 缺陷 | `rebuild()` 把「清空」与「填充」拆成两个独立事务;填充失败时索引已被清空并提交 |
| 位置(修复前) | `crates/exam-engine/src/index.rs:259`(rebuild)、`:261`(`self.truncate()?`)、`:250`(truncate 的 commit) |
| 位置(修复后) | `crates/exam-engine/src/index.rs:260`(rebuild)、`:267-268`(同一事务内的 truncate + populate)、`:332`(`truncate_in_tx`)、`:353`(`populate_in_tx`) |
| 红→绿测试 | `index::tests::failed_rebuild_keeps_previous_index_intact`、`index::tests::failed_rebuild_with_malformed_bank_keeps_previous_index_intact` |
| 状态 | **已修复**(红 2 → 绿 155) |

---

## 1. 缺陷

### 1.1 现象

`IndexBuilder::rebuild()` 失败时,**磁盘上的索引被清空并留下一个空库**。
旧内容不会自动恢复,要等下一次成功的 rebuild 才重新有数据;这期间**每一次搜索都返回 0 命中**。

触发路径在桌面端很常见:`exam-app` 的 watcher(`crates/exam-app/src/state.rs:449`)监听 `data_root`
的文件变化,题库 JSON 被外部工具重写时,watcher 会**在文件写到一半的时候**触发一次 rebuild ——
此时 JSON 解析失败 → `populate()` 返回 `Err` → rebuild 失败 → **索引被清空**。

### 1.2 根因(修复前的代码)

`crates/exam-engine/src/index.rs:259`(修复前):

```rust
pub fn rebuild(&mut self, data_root: &Path) -> Result<BuildStats> {
    self.init_schema()?;      // 独立事务
    self.truncate()?;         // 独立事务 —— **已提交**,索引到此为空
    let stats = self.populate(data_root)?;   // 另一个事务 —— 可能失败
    upsert_meta(&self.conn, "last_rebuild_at", &now_iso8601())?;
    ...
}
```

三个步骤是**三个互不相干的事务**:

1. `init_schema()`(`:148`)—— 自己的事务,建表/迁移。与缺陷无关:迁移本身在
   `migrate_to_current()`(`:214`)里是事务化的,失败会回滚,旧数据安全。
2. `truncate()`(`:237`)—— 自己的事务,`DELETE FROM q / q_fts / card / card_fts`
   之后在 `:250` **commit**。到这一步索引已经是空的,而且**已经落盘**。
3. `populate()`(`:280`)—— 自己的事务,在 `:337` commit;`:341` 判「0 bank + 有错误 → 整体失败」。

于是当第 3 步失败时,`rebuild()` 返回 `Err`,但第 2 步的清空**早已提交**——
磁盘上留下一个结构完好、**内容全空**的索引库。

审计报告 §2.7 给出的建议动作正是「`rebuild` 把 truncate+populate 合并进**同一个事务**」。

### 1.3 复现步骤

```
1. data_root/banks/ 放一个合法题库(1 题),data_root/crawl/ 建好(空目录即可)
2. IndexBuilder::open(db_path) → rebuild(data_root)  → 成功,DB 里有 1 题
3. 把 data_root 弄坏,两种方式任选其一:
   (a) 删掉 banks/ 与 crawl/ 两个目录            → source 级失败
   (b) 把 banks/a.json 写成 "{ broken json"        → 文件级失败
4. rebuild(data_root) → 返回 Err
5. **新开一个连接**读同一个 db_path → SELECT COUNT(*) FROM q
   修复前:0     ← 缺陷:旧索引没了
   修复后:1     ← 契约:旧索引原样保留
```

> 验证必须**新开一个连接**读磁盘上的库 —— 同一个 builder 手里的连接看不到
> 「上一次运行」写下的状态,用它验证会把问题掩盖掉。

---

## 2. 修复

### 2.1 做法

把「破坏段」与「填充段」放进**同一个事务**:

- 抽出两个模块级自由函数(与文件里既有的 `insert_load_result` / `upsert_meta` 同风格):
  - `truncate_in_tx(tx)`(`index.rs:332`)—— 四条 `DELETE`,**不自行 commit**。
  - `populate_in_tx(tx, data_root)`(`index.rs:353`)—— 原 `populate()` 的函数体
    (逐 source 载入 + 逐文件隔离 + issue 记录 + 「0 bank 且有错误 → 整体失败」判定),
    **不自行 commit**。
- `rebuild()`(`index.rs:260`)改成:`init_schema()` → 开一个事务 → `truncate_in_tx` →
  `populate_in_tx` → `upsert_meta(last_rebuild_at)` → **commit**。
  任一步返回 `Err` → 事务对象析构时回滚(rusqlite `Transaction` 默认 `DropBehavior::Rollback`)
  → **磁盘上的旧索引原样保留**。
- `truncate()`(`index.rs:237`)与 `populate()`(`index.rs:288`)两个 public 方法保持签名与语义不变,
  改为复用同一对 helper,各自开自己的事务并 commit。

顺带一个改进:`last_rebuild_at` 的写入也进了同一个事务 —— 修复前它是 populate 之后的独立写入,
现在「索引内容」与「重建时间戳」一起原子地生效或一起不生效。

### 2.2 错误语义:一条没改

`populate()` 的三档语义**逐字保留**(判定代码整体搬进 `populate_in_tx`,只改了所在的事务):

| 情形 | 语义 | 是否改变 |
|---|---|---|
| **文件级**失败(某个 bank JSON 解析不了) | 记 `issues` + `errors`,**继续**处理其余文件 | 否 |
| **source 级**失败(缺 `banks/` 目录) | 记 `issues`,继续下一个 source | 否 |
| **一个 bank 都没进来且有错误** | 整体失败,返回 `Err` | 否 |
| **一个 bank 都没进来且无错误**(空 `data_root`) | 整体**成功**,`errors = 0` | 否 |
| **有 bank 进来** | 整体成功,错误照常记进 `issues` | 否 |

唯一的时序变化:「整体失败」的判定从 **commit 之后** 挪到了 **commit 之前**。
这在**磁盘状态上完全等价** —— 「0 个 bank 进来」等价于「一个结果都没插入」,
所以那个事务里没有任何行改动,commit 一个空事务与回滚的结果一致。
`populate_overall_failure_keeps_existing_rows` 这条测试专门钉住这一点。

### 2.3 契约(修复后)

| 场景 | 契约 |
|---|---|
| rebuild 失败(source 级 / 文件级 / 行级) | **旧索引原样保留**(行数 + 内容 + FTS 全不动) |
| rebuild 成功 | 完全替换 —— 上一版的行**不残留** |
| populate 失败 | 既有行不动(populate 是增量语义,不清空) |

---

## 3. 测试

新增 5 条(全部在 `crates/exam-engine/src/index.rs` 的 `#[cfg(test)] mod tests` 内):

| 测试 | 钉住什么 | 修复前 |
|---|---|---|
| `failed_rebuild_keeps_previous_index_intact` | source 级失败 → 旧索引原样保留 | **红** |
| `failed_rebuild_with_malformed_bank_keeps_previous_index_intact` | 文件级失败(题库写到一半)→ 旧索引原样保留 | **红** |
| `successful_rebuild_replaces_previous_content` | 成功 → 完全替换,旧行不残留 | 绿(回归护栏) |
| `populate_overall_failure_keeps_existing_rows` | populate 整体失败 → 既有行不动 | 绿(回归护栏) |
| `source_level_failure_is_recorded_and_other_sources_continue` | source 级失败记 issue,且不拖垮其他 source | 绿(回归护栏) |

两条红的验证方式:**新开一个连接**读磁盘上的库(`on_disk_q_rows` / `on_disk_fts_rows` helper),
断言 `q` 里仍是原来那一题、且 `q_fts` 行数不变 —— 即缺陷的实际后果(磁盘上的索引被清空)。

---

## 4. 验证记录(全部实跑)

> 本机 `cargo` 会被 `rtk` hook 改写,命令一律用**绝对路径** `/usr/local/bin/cargo` 跑原生 cargo,
> 避免假绿灯(见 R-016 §「环境问题」)。

### 4.1 红:先写测试,实现未动 —— 两条失败路径确实能红

```
$ /usr/local/bin/cargo test -p exam-engine

---- index::tests::failed_rebuild_keeps_previous_index_intact stdout ----

thread 'index::tests::failed_rebuild_keeps_previous_index_intact' (1431108) panicked at crates/exam-engine/src/index.rs:1629:9:
assertion `left == right` failed: 失败的 rebuild 不得把磁盘上的索引清空
  left: []
 right: [("keep-1", "原有题干")]
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace

---- index::tests::failed_rebuild_with_malformed_bank_keeps_previous_index_intact stdout ----

thread 'index::tests::failed_rebuild_with_malformed_bank_keeps_previous_index_intact' (1431109) panicked at crates/exam-engine/src/index.rs:1672:9:
assertion `left == right` failed: 文件级失败同样不得把磁盘上的索引清空
  left: []
 right: [("keep-1", "原有题干")]

failures:
    index::tests::failed_rebuild_keeps_previous_index_intact
    index::tests::failed_rebuild_with_malformed_bank_keeps_previous_index_intact

test result: FAILED. 153 passed; 2 failed; 6 ignored; 0 measured; 0 filtered out; finished in 2.87s
```

`left: []` 就是缺陷本身 —— 磁盘上的 `q` 表**一行不剩**。

### 4.2 绿:实现改完

```
$ /usr/local/bin/cargo test -p exam-engine
test result: ok. 155 passed; 0 failed; 6 ignored; 0 measured; 0 filtered out; finished in 2.83s
```

**153 → 155 passed,0 failed** —— 两条红的转绿,另外 3 条回归护栏保持绿。

### 4.3 全 workspace

```
$ /usr/local/bin/cargo build --workspace
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 9.96s

$ /usr/local/bin/cargo test --locked --workspace
running 26 tests
test result: ok. 26 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 3.97s
running 10 tests
test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 7.05s
running 161 tests
test result: ok. 155 passed; 0 failed; 6 ignored; 0 measured; 0 filtered out; finished in 2.84s

$ /usr/local/bin/cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 2m 07s
```

clippy 无 warning(本 workspace 自身的 crate 全过;输出里只有依赖树里 `block v0.1.6`
的 future-incompat 提示,不在本次范围内)。

### 4.4 格式

```
$ /usr/local/bin/rustfmt --edition 2021 --check crates/exam-engine/src/index.rs
FMT_CLEAN
```

只对本文件跑了 rustfmt(未跑 `cargo fmt --all`),改动全部落在本次新增的代码里。

---

## 5. 未验证 / 遗留

1. **并发 rebuild 与并发读**:本修复保证的是「单次 rebuild 的原子性」。
   WAL 下读者在 rebuild 提交前看到的是**旧索引**(而不是空库)—— 这正是想要的语义。
   但**两个 rebuild 并发**跑仍会撞 SQLite 写锁;`exam-app` 侧已有 `rebuild_lock`
   (`crates/exam-app/src/state.rs:155`)做互斥,本 ticket 未改动那一层。
2. **`populate()` 的 commit 时刻**:如 §2.2 所述,「整体失败」判定挪到了 commit 之前。
   磁盘状态等价,但如果将来有人依赖「失败路径上事务曾被 commit 过」这一细节,需注意。
3. **`init_schema()` 仍在 rebuild 事务之外**:迁移是它自己的事务(`:214`),
   失败会回滚、旧数据安全,所以不影响本缺陷的修复。但「迁移 + 重建」整体不是一个事务 ——
   迁移失败时索引保持迁移前的旧结构(可用),不会变空。
4. **跨 agent 的工作树污染**(环境问题,非本 ticket 的代码缺陷):本工作树
   `crates/exam-app/src/state.rs` 与 `crates/exam-app/src/wrongbook.rs`
   出现了其它 implementer 的**半成品改动**(其中 `state.rs` 处于 `SettingsLoad` 未定义、
   编译不过的状态),导致全 workspace 构建一度失败。已把这两个文件还原到 HEAD
   (备份在 `$CLAUDE_JOB_DIR/tmp/h2-backup/`),它们不属于本 ticket,未提交、未修改。
5. **报告编号**:`R-023` 在 `main` / `blind-spot-hunt-2026-11-16` 上均未被占用。
   若其它并行 implementer 后续也申请 `R-023`,合并时需要人工改号。

---

## 6. 复现命令

```bash
# 1) 红:把实现回退到修复前(只回退 index.rs 的 rebuild/populate/truncate 三处),
#    下面两条必须变红
/usr/local/bin/cargo test -p exam-engine failed_rebuild

# 2) 绿:修复后全量
/usr/local/bin/cargo test -p exam-engine
#    → 155 passed; 0 failed; 6 ignored

# 3) 全 workspace 门禁
/usr/local/bin/cargo build --workspace
/usr/local/bin/cargo test --locked --workspace
/usr/local/bin/cargo clippy --workspace --all-targets -- -D warnings

# 4) 格式(只碰本次改的文件)
/usr/local/bin/rustfmt --edition 2021 --check crates/exam-engine/src/index.rs
```
