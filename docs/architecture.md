# exam-lookup-rs 架构

> 数据流、crate 布局、模块边界。`docs/reports/` 留底的不可绕过项以 R-* 引用。

## 数据流

```
┌──────────────────────────────────────────────────────────┐
│ x_videos-dowloads/exam-lookup/        ← 只读,Python 产出 │
│   banks/*.json                                            │
│   answers_*.json  ← 跳过(schema 不同)                     │
│   crawl/问答*.json                                        │
└─────────────┬────────────────────────────────────────────┘
              │ Source::load(path)
┌─────────────▼────────────────────────────────────────────┐
│ exam-engine (lib, 195 tests)                              │
│   source/json_banks.rs    inventory 注册                  │
│   source/crawl_cards.rs   问答 split                       │
│   index.rs               CREATE 5 tables,跑全量 insert     │
│   search.rs              FTS5 bm25 + LIKE fallback         │
│   scheduler.rs           6 档 Interval 调度                │
│   cache.rs               Fresh/Stale/Expired              │
└─────────────┬────────────────────────────────────────────┘
              │ 3 路接口
┌──────────────────────────────┬────────────────────────────┐
│   exam-cli (clap)            │  exam-app (Dioxus 0.7.9)   │
│   sources/load/index/search/ │  /ask /practice /cards     │
│   dump/dump-cards/cache/     │  /wrong /settings          │
│   tick/run                   │                            │
```

## Crate 边界

| Crate | 依赖 | 作用 | 状态 |
|------|------|------|------|
| `exam-engine` | rusqlite / serde / inventory / thiserror | 纯数据 lib,无 GUI | ✅ 195 tests |
| `exam-cli` | exam-engine / clap | CLI 入口 | ✅ 9 个子命令 + 13 条集成测试 |
| `exam-app` | exam-engine / dioxus 0.7.9 | Dioxus desktop | ✅ 6 个路由页 + 64 条测试 |

## 模块边界

| 模块 | 责任 | 不可做 |
|------|------|--------|
| `types.rs` | newtype (BankId/QuestionId/CardId) + DTO | 不解析 |
| `error.rs` | thiserror 枚举,顶层 anyhow 转接 | 不静默吞错 |
| `source/*` | 读 JSON → `LoadOutcome`(Vec<LoadResult> + 逐文件 issues) | 不入 SQLite |
| `index.rs` | LoadResult → SQLite INSERT | 不解析 |
| `search.rs` | SearchQuery → Vec<Hit/CardHit> | 不存结果 |
| `scheduler.rs` | Interval → 调度循环 | 不解析 |
| `cache.rs` | 三态 + SQLite 持久化 | 不读源 |

## 不变量

1. `index.sqlite` 是**派生数据**,可删可重建;`banks/` + `crawl/` 是 source of truth
2. 错题本在 `~/Library/Application Support/exam-lookup-rs/` (R-006)
3. 所有 load 失败 → `CacheStatus::Expired` + `R-007`;**会重试**,按 source 指数退避(5s → 10s → … → 300s 封顶)
4. 文档 parse (PDF/HTML) 延后到 Phase 后 (R-002 部分关闭)

## 性能预算(R-PERF)

| 指标 | 基线(P25) | 上限 |
|------|------|------|
| `build_index` (200 + 200) | 16.845 ms | 35 ms(粗网)+ **比值 ≤ 0.85** |
| `search_fts` (单 CJK) | ~1.13 ms | 2.5 ms |
| `search_like` (LIKE 兜底路径) | ~0.90 ms | 3.0 ms |

发版前 `cargo bench --bench perf` 数字不退化。

**`build_index` 有两道门**(2026-11-25 起,R-057):**比值**判据(生产路径 vs `RETURNING`
对照变体,同一轮同机量 ⇒ **机器无关**,抓「已知回归」)+ **绝对阈值 35 ms × 机器速度系数**
(兜住慢机器,系数由对照变体量出来,夹在 [0.5, 4.0])。