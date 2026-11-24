# R-051 — UI 去重:`ask` / `cards` 两页合一 + 测试支撑归位

**轮次**:2026-11-24 通读全项目轮(U2)
**集成分支**:`audit-2026-11-24`
**改动文件**:`crates/exam-app/src/ui/{ask,cards,common,mod,practice,settings,shell}.rs`
+ 新增 `crates/exam-app/src/ui/{test_support,dedup_guard,ssr_dump}.rs`(后两个仅测试构建)

---

## 1. 改之前:两页各抄一遍

上一轮 code review(Standards 轴)的 §5.2 第 8 条:

> `ui/ask.rs` 与 `ui/cards.rs` 81% 重复;`fixture_state` / `render_with_state` 在 4 处各抄一遍

实测:

| 文件 | 行数 |
|---|---|
| `ui/ask.rs` | 179 |
| `ui/cards.rs` | 175 |
| **两文件逐行相同的内容** | **150 行**(按排序后取交集算) |

也就是说 354 行里有一半是**逐字重复**。两个页面只有三处真的不同:
调哪个 engine 函数(`search` / `search_cards`)、limit(16 / 32)、标题与提示文案。

另外 `DbStatusBadge`(在 `shell.rs`)与 `DbStatusBanner`(在 `common.rs`)是两个近义组件,
分别长在顶栏与页头,各自实现了一遍同样的样式 —— §5.2 第 9 条。

## 2. 改之后

### 2.1 共享实现收到 `ui/common.rs`

| 抽出 | 说明 |
|---|---|
| `HitView` + `HitBody` | **一条命中结果的统一视图**。题库命中(`SearchHit`:题干 + 答案)与卡片命中(`CardHit`:标题 + 正文 + 来源说明)的**外壳**(序号 / 命中方式 / 来源 / 分数)完全一样,只有正文不同 —— 于是正文收敛成 `HitBody` 枚举,共享组件**不必泛型化** |
| `SearchPageSpec` | 抽出共享实现之后,每个页面要说明的**全部差异**(引擎调用、limit、标题、提示文案、结果渲染) |
| `DbStatusIndicator` + `DbStatusVariant` | `DbStatusBadge` 与 `DbStatusBanner` 合并成一个组件,两种呈现方式由 `variant` 区分 |

### 2.2 行数

| | 改之前 | 改之后 |
|---|---|---|
| `ui/ask.rs` | 179 | **72** |
| `ui/cards.rs` | 175 | **70** |
| 两页合计 | 354 | **142**(−60%) |
| `ui/common.rs` | 235 | 605(共享实现 + 测试支撑都归这里) |

### 2.3 测试支撑归位

`fixture_state` / `render_with_state` 原来在 4 处各抄一遍
(`ask` / `cards` / `practice` / `settings` 的测试模块)——
现在统一到 `ui/test_support.rs`(仅测试构建存在)。

## 3. 怎么证明「行为没变」

### 3.1 字节级:各页 SSR HTML 前后对比

`ui/ssr_dump.rs`(仅测试构建)把 4 个页面的 SSR HTML 落盘:

```bash
SSR_DUMP_DIR=/tmp/before cargo test -p exam-app ui::ssr_dump   # 重构前
SSR_DUMP_DIR=/tmp/after  cargo test -p exam-app ui::ssr_dump   # 重构后
```

结果:**`ask.html` / `cards.html` / `practice.html` / `settings.html` 四份归一化后
(把 fixture 的随机临时目录名换成占位符)逐字节一致**。

> 未设 `SSR_DUMP_DIR` 时该用例**跳过**而不是失败 —— 否则默认的 `cargo test` 会红。

### 3.2 回归守卫:防重复再回来

`ui/dedup_guard.rs` 读的是**源码文本**(`include_str!`),不是运行时行为。

**为什么必须读源码**:要防的是「有人把抽出去的那段又抄回来」——
抄回来的代码**运行时行为完全正常**,四份都能跑通、能变绿,
只有「同一段实现出现在几个文件里」这件事变了。纯行为的断言看不见这件事,只有源码计数看得见。

**红的方式**(实跑确认,rc = 101):把共享实现里的搜索框那一段抄回 `ui/ask.rs`,
`search_input_markup_is_written_once` 立刻变红。

## 4. 验收

```
cargo test --locked --workspace
   exam-app 71 → 81 passed(+10:去重守卫 6 + 共享支撑调整)
   exam-cli 13 · exam-engine 197(未动)
   → 全绿,0 failed / 0 ignored
cargo clippy --workspace --all-targets -- -D warnings → exit 0
cargo fmt --all -- --check → exit 0
```

## 5. 说明

- **判题 / 检索 / 索引逻辑一个字没动** —— 本次只重排 UI 层。
- 共享组件**没有泛型化**:用 `HitBody` 枚举收敛两种命中类型,
  比给组件加泛型参数可读性好(泛型会一路传染到 `SearchPageSpec` 与调用点)。
- 页面差异全部集中在 `SearchPageSpec` 一个结构体里 —— 想看两页差在哪,看它就够了。
