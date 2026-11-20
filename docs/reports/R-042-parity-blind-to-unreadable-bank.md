# R-042 — parity 门禁对「整个题库文件读不出来」完全失明(C-01,P0)

**轮次**:2026-11-20 通读全项目轮
**集成分支**:`audit-2026-11-20`
**严重度**:P0 —— 门禁的**唯一价值**就是「Rust 侧没有比 Python 侧少东西」,而它偏偏抓不到这一类

## 1. 问题

parity 门禁的两侧**共享同一套「坏文件就跳过」的语义**:

- Python 侧 `scripts/dump_banks.py`:JSON 解析失败 → `continue`(静默跳过)
- Rust 侧 `crates/exam-cli/src/main.rs::run_dump`:文件级 issue → 打印 `! 跳过 <path>` 后**继续**

于是「两侧同时少了同一个文件」看起来是**一致**的。审计实测:

```
$ python3 -c "... p.write_bytes(p.read_bytes()[:len//2])"   # 截断 banks/comm-safety-50.json
$ bash scripts/dump_parity.sh <root> /tmp/parity-corrupt
[2/4] Python dump ...
dump_banks: wrote 1718 questions to .../py_dump.json          ← 1768 → 1718
[3/4] Rust dump ...
! 跳过 .../banks/comm-safety-50.json: json parse error at ...: EOF while parsing a string
dump 写入 .../rust_dump.json (1718 题, 来自 2 sources)
[4/4] 题目级比较 ...
题目级 parity: 0 / 1718 题不一致 (0.00%,阈值 0.00%)            ← 差异率 0.00%
  bank meta: 0 / 16 个 bank 不一致                              ← bank 数从 17 掉到 16,没人管
  _meta.total_questions: python=1718, rust=1718 ✓              ← 两侧都自称 1718,自洽
✅ parity OK
$ echo $?
0                                                                ← 门禁绿
```

**50 道题凭空消失,门禁报绿。** 那一行 `! 跳过` 是唯一的线索,而 `dump_parity.sh`
从不去看 Rust 的 stderr(它只看 `parity_check.py` 的退出码)。

R-017 §7 登记的既有盲区清单里**没有这一条** —— 它是新的。

## 2. 改动

让两侧对「坏语料」的处置**不对称**:坏文件必须让门禁红。

### 2.1 `scripts/dump_banks.py` —— 解析失败 ⇒ 非零退出

原来是 `except Exception: continue`。现在收集失败、逐个点名、**在落盘之前**返回 1:

```
dump_banks: 1 个题库文件解析失败 —— 语料不完整,门禁必须判红:
  ! 解析失败 broken.json: JSONDecodeError: Invalid control character at: line 2 column 61 (char 96)
```

明确跳过规则(`answers_*.json` / `selftest` / `*.json.bak`)保持不变 —— 那些是**有意的**跳过,
不是失败。

### 2.2 `scripts/dump_parity.sh` —— Rust 侧跳过文件 ⇒ 判红

Rust 的 stderr 先落盘再回显,然后按它判定:

```
if grep -q '^! 跳过 ' "$RUST_STDERR"; then ... exit 1; fi
```

只匹配**文件级**跳过(`! 跳过 <path>`)。整个 source 加载失败的情形,Rust 的 `dump` 本来就
非零退出(`s.load(data_root)?`),由上一层的分支兜住,不会重复判红、也不会误伤
「语料里本来就没有 crawl/」这种情况。

## 3. 验收(三份语料,rc 全部实跑)

| 语料 | 期望 | 实测 |
|---|---|---|
| 健康语料(2 题 + 1 卡片) | 绿 | **rc=0** ✅「✅ parity 流程全部通过」 |
| **截断的 bank 文件**(JSON 坏) | 红 | **rc=1** ✅ Python 侧点名 `broken.json` |
| **可解析但 schema 不符的 bank**(缺 `meta`) | 红 | **rc=1** ✅「❌ Rust 侧跳过题库文件」 |
| **真实语料**(17 banks / 1768 题) | 绿 | **rc=0** ✅「✅ parity OK」 |

第三种值得单说:那个文件 Python 能解析、Rust 不能(缺 `meta` 字段)—— 它测的是**另一侧**
的失明,正是 2.2 那条检查存在的理由。

## 4. 为什么不做「期望值文件」

审计提过第三个方案:门禁接受 `--expect-banks N --expect-questions M`(或一份入库的
expectations 文件)。本轮**没做**,理由:那份期望值要跟着上游语料的增长手工更新,
一旦忘了更新,门禁要么误红、要么被人随手改大 —— 而「阈值可以被人调大到掩盖回归」
这个坑本轮刚在 perf 门禁上踩过一遍(C-03)。「坏文件必须判红」是自维护的:
语料健康就绿,语料坏了就红,不需要任何人工维护的常量。
