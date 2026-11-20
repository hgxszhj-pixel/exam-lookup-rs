# R-026 — 文档漂移修正:`HANDOFF.md` 与仓库实况对齐(2026-11-16)

**Ticket**:HANDOFF 文档漂移修正(盲区狩猎轮 §2.5「文档漂移(实测)」的 P2 动作)
**分支**:`fix/docs-drift`(base = `blind-spot-hunt-2026-11-16` @ `fd5e478`)
**范围**:`HANDOFF.md` + 本报告。**不碰** `docs/plans/`、`crates/**`、`README.md`、`CLAUDE.md`
**来源**:`docs/reports/2026-11-13-lot-map-research-and-code-audit.md` §2.5

> 上游审计写于 2026-11-13,**3 天前代码已经动过**。下面每一条都**重新实测**,
> 审计的 3 条结论里 —— **2 条属实但已过期 / 表述不准**,**1 条只对 `main` 属实**。

---

## 0. 结论摘要

| # | 旧断言(`HANDOFF.md` @ `fd5e478`) | 判定 | 处置 |
|---|---|---|---|
| 1 | `:61` 「223 门课程 / **229** 个文档 / 合计约 **1.29 GB**」 | ❌ 假 —— 实测 187 / 1.05 GB | **改** |
| 2 | `:35` 报表清单只列到 R-016 | ❌ 漏列 R-019 / R-021 / 盲区审计报告 | **补** |
| 3 | `:14` 与 `:338` 「**173 passed**(engine 150 + app **23** + cli 0)」 | ❌ 假 —— 实测 **176**(engine 150 + app **26** + cli 0) | **改** |
| 4 | `:162` Python 侧主库「13.6 MB / schema v1 / **187** 条清单 / **177** 条有正文 / **2,772** chunk」 | ⚠ 2026-10-26 快照已过期(现 16.9 MB / v2 / 192 / 182 / 2,844) | **加复测注记**(保留历史快照) |
| 5 | 审计 §2.5-2「HANDOFF 声称 R-001..R-015」 | ✅ 属实,但**只对 `main` 属实** —— 集成分支早在 `bcf295f` 就改了 | 集成分支无需改;`main` 见 §4 |
| 6 | 审计 §2.5-3「`.omc/` 未被 main 的 `.gitignore` 覆盖」 | ✅ 属实(main 无 / 本分支有) | 不属本任务文件,仅记录 |
| 7 | 审计 §2.5-1「229 vs 187 = 同一个 HANDOFF 自相矛盾」 | ⚠ 结论对、**理由不准**(见 §2.1) | 改数字 |

---

## 1. 验证环境(为什么这些数字可信)

**踩到的坑 1 —— 审计的行号对不上。** 审计写 `HANDOFF.md:55` / `:150`,
但 `main` 的 `:55` 是「3 reviewer 并行…」、`:150` 是「# CLI smoke」,集成分支上也不是那两行。
只有 §2.5-2 的 `:33` 精确命中 `main`。→ 本报告一律 **实测命令 + 实测输出**,不引用审计行号。

**踩到的坑 2 —— 共享 worktree 会污染 `cargo test`。** 首次实跑拿到 `engine 150 / app 32 / 8 failed`,
是别的 agent 正在同一目录改 `crates/` 并 checkout 分支,编到半截的源码被编进去了。
最终数字取自 **独立 worktree + 独立 `CARGO_TARGET_DIR` + 干净树 @ `fd5e478`**:

```bash
$ CARGO_TARGET_DIR=<isolated> cargo test --workspace --no-fail-fast
   exam_app   : test result: ok. 26 passed; 0 failed; 0 ignored
   exam_cli   : test result: ok. 0 passed; 0 failed; 0 ignored
   exam_engine: test result: ok. 150 passed; 0 failed; 6 ignored
   Doc-tests  : test result: ok. 0 passed; 0 failed; 0 ignored
```

**engine 的 6 个 `#[ignore]` 不是坏了** —— 是 T4a 钉住的 6 项已知未修缺陷(`R-021`),故意红着等下一轮修。

---

## 2. 逐条:假断言 → 验证命令 → 改后的字

### 2.1 「229 个文档 / 1.29 GB」→ 实测 187 / 1.05 GB

**旧断言**(`HANDOFF.md:61`,fd5e478):

> `**数据源**:知学云 \`kc.zhixueyun.com\` 本人账号「我的学习」—— 223 门课程 / 229 个文档 / 合计约 1.29 GB`

**验证命令与实测输出**(产物在主 checkout 工作区,未入库):

```bash
$ python3 -c "import json; d=json.load(open('docs/platform-training-docs.json')); \
    print('docs', len(d['docs']), 'courses', d['courses']); \
    print('bytes', sum(int(x['size']) for x in d['docs']))"
docs 187 courses 223
bytes 1049806066

$ # .md 的表格:187 个数据行 + 10 组表头 + 10 组分隔行 = 207 行以 | 开头
$ grep -c '^|' docs/platform-training-docs.md
207
$ # .md 自己的头部就写着(账号行在**第 6 行**,`head -5` 只到标题行):
$ head -6 docs/platform-training-docs.md | grep 文档
# 知学云培训文档清单（按专业分组）
- 账号：本人（我的学习）——课程 223 门、文档 187 个
```

**结论**:**187** 是真的(3 个独立来源互相印证:JSON `docs` 数组、MD 表格数据行、MD 自己的头部);
`223 门课程` 也对得上 JSON 的 `courses: 223`;只有 **229** 和 **1.29 GB** 是错的。
真实总量 **1,049,806,066 B ≈ 1.05 GB**。

**「229 vs 187 自相矛盾」到底矛盾在哪?** —— 审计说的两处**不是同一个东西**:
`:162` 的「187 条清单」指的是 **Python 侧仓库**的 `jr/out/docs.sqlite`(主库),
不是 `docs/platform-training-docs.json`。但实测证明**两者是同一份清单**:

```bash
$ python3 - <<'EOF'
import json, sqlite3
inv = json.load(open('.../docs/platform-training-docs.json'))
inv_names = {d['name'] for d in inv['docs']}
c = sqlite3.connect('file:.../jr/out/docs.sqlite?mode=ro', uri=True)
sq = {r[0] for r in c.execute('select name from documents')}
print('inv', len(inv_names), 'sqlite', len(sq), 'overlap', len(inv_names & sq),
      'inv_only', len(inv_names - sq), 'sqlite_only', len(sq - inv_names))
EOF
inv 185 sqlite 190 overlap 185 inv_only 0 sqlite_only 5
```

(`187` 条 → 185 个**唯一**名字,因为有 2 个不同文档同名。)
→ 所以确实是**同一份数据集**,矛盾成立,**「229」是那个错的**。

**改后**(`HANDOFF.md:61`):

> `**数据源**:知学云 \`kc.zhixueyun.com\` 本人账号「我的学习」—— 223 门课程 / 187 个文档 / 合计约 1.05 GB(1,049,806,066 B)`

---

### 2.2 报表清单漏列 R-019 / R-021 / 盲区审计报告

**旧断言**(`HANDOFF.md:35`,fd5e478):

> `报表:\`docs/reports/R-001..R-013\` + \`R-015\` + **\`R-016\`(…)**(**无 R-014**) + \`R-COVERAGE.md\` + \`R-PERF.md\` + \`R-FINAL.md\` + **\`docs/plans/2026-10-12-audit-fix.md\`** + **\`docs/plans/2026-10-12-watcher-integration.md\`**`

**验证命令**:

```bash
$ git ls-tree --name-only blind-spot-hunt-2026-11-16 docs/reports/
2026-11-13-lot-map-research-and-code-audit.md  R-001.md … R-013.md
R-015-dump-parity.md  R-016-code-audit-2026-11-04.md
R-019-practice-grading.md  R-021-engine-known-defects-pinned.md
R-COVERAGE.md  R-FINAL.md  R-PERF.md
```

**结论**:清单**漏了 3 个**已在仓的真实产物(`R-019` 练习页判题 / `R-021` engine 钉红 / 盲区审计报告),
也漏了计划文件 `docs/plans/2026-11-13-blind-spot-hunt.md`。

**改后**(`HANDOFF.md:35-36`):

> `报表:\`docs/reports/R-001..R-013\` + \`R-015\` + **\`R-016\`(…)** + \`R-019\`(练习页判题抽纯函数)+ \`R-021\`(engine 侧 6 项已知缺陷钉成能红的测试)+ \`R-COVERAGE.md\` + \`R-PERF.md\` + \`R-FINAL.md\` + \`2026-11-13-lot-map-research-and-code-audit.md\`(盲区审计)+ **\`docs/plans/2026-10-12-audit-fix.md\`** + **\`docs/plans/2026-10-12-watcher-integration.md\`** + **\`docs/plans/2026-11-13-blind-spot-hunt.md\`**`
>
> `编号缺口 \`R-014\` / \`R-018\` / \`R-020\` —— **从未存在过**(\`git log --all --diff-filter=A -- 'docs/reports/R-014*'\` 为空);按 \`docs/agents/issue-tracker.md\` 约定,报告 ID 三位递增、**不复用**`

---

### 2.3 「173 passed(engine 150 + app 23 + cli 0)」→ 实测 176(engine 150 + app 26 + cli 0)

**旧断言**(`HANDOFF.md:14` 当前状态表 + `HANDOFF.md:338` 验收命令注释):

> `| Tests | **173 passed** (engine 150 + app 23 + cli 0)— … |`
> `cargo test --workspace    # 173 passed (engine 150 / app 23 / cli 0)`

**验证命令与实测输出**(独立 target dir,干净树 @ `fd5e478`):

```bash
$ cargo test --workspace --no-fail-fast
test result: ok. 26 passed;  0 failed; 0 ignored   # exam_app
test result: ok.  0 passed;  0 failed; 0 ignored   # exam_cli
test result: ok. 150 passed; 0 failed; 6 ignored   # exam_engine
```

**结论**:**engine 150 ✓、cli 0 ✓,但 app 是 26 不是 23** —— 差的 3 个是
T5(`bcf28fd` 判题抽纯函数)新增的测试函数(`R-019` 的 47 条表驱动用例装在这 3 个函数里)。
总数 **176**。`173` 是 T5 合并**之前**(`77f4257`)的数字,合完 T5 的 `fd5e478` 就过期了。

**改后**(`HANDOFF.md:14`):

> `| Tests | **176 passed** (engine 150 + app 26 + cli 0;engine 另有 6 项 \`#[ignore]\` = T4a 钉住的已知未修缺陷)— 历史:… → 173 门禁真接线 +20(2026-11-04)→ **176 判题抽纯函数 +3(2026-11-13)** |`

**改后**(`HANDOFF.md:344`):

> `cargo test --workspace    # 176 passed (engine 150 / app 26 / cli 0;engine 另有 6 ignored)`

---

### 2.4 Python 侧主库快照已过期 → 加复测注记(不改历史行)

**旧断言**(`HANDOFF.md:162`,属于「2026-10-26 资料库改 SQLite 主库」小节):

> `- 主库:\`exam-lookup/jr/out/docs.sqlite\`(13.6 MB,schema v1,187 条清单 / 177 条有正文 / 2,772 chunk)`

**验证命令与实测输出**:

```bash
$ python3 - <<'EOF'
import sqlite3, os
db='/Users/hgxszhj/x_videos-dowloads/exam-lookup/jr/out/docs.sqlite'
print('size', os.path.getsize(db), '=> %.1f MB' % (os.path.getsize(db)/1024/1024))
c=sqlite3.connect('file:'+db+'?mode=ro', uri=True)
print('user_version', c.execute('pragma user_version').fetchone()[0])
print('documents', c.execute('select count(*) from documents').fetchone()[0])
print('chars>0  ', c.execute('select count(*) from documents where chars>0').fetchone()[0])
print('chunks   ', c.execute('select count(*) from chunks').fetchone()[0])
EOF
size 17731584 => 16.9 MB
user_version 2
documents 192
chars>0   182
chunks    2844
```

**判定**:这行是 **2026-10-26 的快照**,2026-10-26 那天它是真的;Python 侧主库此后又长过
(13.6→16.9 MB、schema v1→v2、187→192 documents、2,772→2,844 chunk)。
**不重写历史行**(那天它确实成立),而是按本文件既有体例加一条带日期的复测注记。

**改后**(接在 `:170` 的「2026-11-05 补记」之后):

> `> ⚠ **2026-11-16 复测**:上面那行是 **2026-10-26 的快照**,Python 侧主库此后又长过 ——`
> `> \`jr/out/docs.sqlite\` 现在 **16.9 MB / \`user_version=2\` / 192 条 documents(其中 182 条 \`chars>0\`)/ 2,844 chunk**。`
> `> 该库仍在变动,数字以实测为准(复算:\`sqlite3\` 只读打开数 \`documents\` / \`chunks\` 行数)。`

---

## 3. 顺手复核:**没有**漂移的断言(别乱改)

审计 §2.5 只点了 3 条,但 `HANDOFF.md` 里数字极多,逐条实测过一遍。
下面这些**经实测仍然为真**,**一律没动**:

| 断言 | 位置 | 实测 | 结论 |
|---|---|---|---|
| `22 banks / 1768 Q / 1278 cards / 0 errors` | `:17` | `cargo run --example smoke_realdata` → `[smoke] rebuild OK in 1.28s — banks=22 questions=1768 cards=1278 errors=0` | ✅ 真 |
| 题目级 parity `0/1768(0.00%)` | `:17` | `scripts/dump_parity.sh` → `题目级 parity: 0 / 1768 题不一致 (0.00%,阈值 1.00%)` | ✅ 真 |
| Python 侧 `17 banks` | `:17` | `ls banks/*.json \| wc -l` → 17 | ✅ 真 |
| clippy `-D warnings` exit 0 | `:15` | `cargo clippy --workspace --all-targets -- -D warnings` → exit 0 | ✅ 真 |
| `cargo fmt --all -- --check` clean | `:340` | exit 0 | ✅ 真 |
| main HEAD = `c06aca2` | `:274` | `git log --oneline -1 main` → `c06aca2` | ✅ 真 |
| 主 checkout「28 个已改 + 3 个未跟踪」 | `:275` | `git status --porcelain` → 31 行(28 个 ` M` + 3 个 `??`) | ✅ 真 |
| 两个未入库产物的大小 49,863 B / 121,267 B | `:310-311` | `stat -f '%z'` → 49863 / 121267 | ✅ 真 |
| `platform-training-docs.*` 未入库 | `:56` | `git log --all --diff-filter=A -- 'docs/platform-training-docs*'` → 空 | ✅ 真 |
| dioxus 实解 0.7.10 | `:330` | `Cargo.lock` → `dioxus 0.7.10`;`Cargo.toml` 声明 `0.7.9` | ✅ 真 |
| `exam-cli` 仍零单测 | `:332` | `ls crates/exam-cli/tests/` → 不存在 | ✅ 真(见 §4) |
| `R-001..R-015` 的错误区间 | — | 集成分支上**已不存在**(见 §4) | ✅ 已修 |

---

## 4. 找到但**没有**在本分支修的(交给对应的人)

1. **`main` 分支的 `HANDOFF.md:33` 仍写着 `R-001..R-015`** —— 审计 §2.5-2 指的就是它。
   集成分支早在 **`bcf295f`**(2026-11-04「P2-5 文档数字与代码对齐」)就改成了
   `R-001..R-013 + R-015 + R-016(无 R-014)`。本分支基于集成分支,**无需再改**;
   等集成分支并回 `main` 时自然带走。**没有改编号**(改编号会打断所有引用这些 ID 的文档)。
2. **R-014 的定性:真实缺口,不是区间写错。**
   `git log --all --diff-filter=A -- 'docs/reports/R-014*'` 为空 → **R-014 从未被创建过**。
   同类缺口还有 **R-018、R-020**(全仓库扫描确认)。按 `docs/agents/issue-tracker.md`
   「报告 ID 三位递增、**不复用**」,这三个号**永远不会被补上**。
   → 本次**不补写、不重编号**,只在 `HANDOFF.md` 里写明「缺口 = 从未存在」,避免后人
   把它当成「文件丢了」而重新造一份、或拿旧号覆盖新报告。
3. **审计 §2.5-3:`.omc/` 未被 `main` 的 `.gitignore` 覆盖** —— 实测 `main` 无 `.omc` 条目、
   本分支 `.gitignore:14` 有。属实,但 `.gitignore` **不归本任务**(`HANDOFF.md` + `docs/reports/` 独占),不动。
4. **`HANDOFF.md:332`「`exam-cli` 仍零单测」** —— 在 `fd5e478` 上**是真的**
   (`crates/exam-cli/tests/` 不存在)。但 T6 已交付 `crates/exam-cli/tests/cli_integration.rs`(10 个用例),
   一旦并入集成分支,这一句与 `:14` 的「cli 0」**同时**过期。→ 不在本分支提前改,
   留给并入 T6 的那一步一起改(见 §5)。
5. **「下次会话候选」里的 PR #2 状态** —— 远端状态本轮**没验**(github 网络不稳、`gh` 未确认登录),
   原样保留。

---

## 5. 遗留:并入 T1/T6 后 HANDOFF 需要再改一次

本分支基于 `fd5e478`(集成分支当前 tip)。T1(parity 门禁,`R-017`)与
T6(`crates/exam-cli/tests/cli_integration.rs`,10 个集成测试)**尚未并入集成分支**。
并入之后 `HANDOFF.md` 至少这三处会再次过期:

| 位置 | 现在 | 并入 T1/T6 后应为 |
|---|---|---|
| `:14` Tests 行 | `176 passed (engine 150 + app 26 + cli 0)` | `+ cli 10` → **186 passed** |
| `:332` | `exam-cli 仍零单测` | 该句作废 |
| `:35` 报表清单 | 无 `R-017` | 补 `R-017`(parity 门禁自举) |

**并入后请重跑一次 §2.3 的计数命令再改**,别照抄本表的 186(其它分支的修复会同时改 app/engine 的数)。

---

## 6. 验证

```bash
$ git diff --stat
 HANDOFF.md | 14 ++++++++++----
 1 file changed, 10 insertions(+), 4 deletions(-)
   (+ 新增 docs/reports/R-026-doc-drift-correction.md)

$ cargo test --workspace --no-fail-fast     # 176 passed / 0 failed / 6 ignored(6 = T4a 钉红)
$ cargo clippy --workspace --all-targets -- -D warnings    # exit 0
$ cargo fmt --all -- --check                               # exit 0
$ cargo run --example smoke_realdata                      # banks=22 questions=1768 cards=1278 errors=0
$ bash scripts/dump_parity.sh                              # parity 0/1768 (0.00%)
```

**本任务只改文档,没碰 `crates/**` —— 代码零影响,以上门禁结果与改前一致。**

---

## 7. 自评

- **Staff 视角**:逐条**实测**再改,每条断言都留了**可复算的命令**;
  改了 4 处 + 补 3 个漏列,没做结构重排。
- **Diff main behavior**:零代码改动。
- **改进建议**:①`HANDOFF.md` 里的数字全是**手抄快照**,建议以后凡是「当前状态」表的数字
  都标注**实测日期 + commit**,像本报告这样 —— 本次 176 / 187 / 1.05 GB 三个数就是这么漂的;
  ②仓库里已经有一个现成的「门禁自举」范式(`scripts/parity_check.py --self-test`),
  文档数字也值得一个 `scripts/check_handoff_numbers.sh` —— 让文档漂移**能变红**,而不是靠人读。
