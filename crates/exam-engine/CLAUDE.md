# CLAUDE.md — exam-engine

Loaded only when Claude works inside `crates/exam-engine/`. The repo-root `CLAUDE.md`
holds the cross-crate commands and the shared invariants; this file holds only what
belongs to the engine.

`exam-engine` is a pure library crate: no GUI, no network, no async runtime. It reads
the Python project's JSON and writes a SQLite index.

## Module boundaries

| Module | Does | Explicitly does NOT |
|---|---|---|
| `types.rs` | newtype (`BankId` / `QuestionId`) + DTOs | parse anything |
| `error.rs` | `EngineError` (thiserror); `anyhow` at the app layer | swallow errors silently |
| `source/*` | read JSON → `Vec<LoadResult>` | **write SQLite** |
| `index.rs` | `LoadResult` → SQLite INSERT | parse |
| `search.rs` | `SearchQuery` → hits | store results |
| `parse.rs` | `norm` / `stem_of` / `cjk_expand` | — |
| `scheduler.rs` | Interval → when to run | parse |
| `cache.rs` | three-state cache + SQLite persistence | read sources |
| `watcher.rs` | `notify` FS watcher primitive | decide when to rebuild |

## The five traps in this crate

1. **`stats.questions` / `stats.cards` are input counts, not DB row counts.**
   `insert_load_result` does `+=1`; a duplicate id is `INSERT OR REPLACE`d. Real row
   counts need `IndexBuilder::stats()` (which runs `COUNT(*)`).

2. **`rebuild` is fail-fast, not fault-tolerant.** `populate` short-circuits on `?`, so
   one failing source fails the whole rebuild. Subdirectories that exist but are empty
   → success with zero stats; a `data_root` missing both `banks/` and `crawl/` →
   `Err(EngineError::Schema)`. This is deliberate — do not "fix" it into per-source
   error collection without being asked.

3. **No trigram tokenizer.** `rusqlite`'s `bundled` feature does not include it. The
   CJK path is: `cjk_expand` (insert a space between Han characters) on write →
   FTS5 `unicode61` → three-stage query: **stem exact → FTS5 bm25 → LIKE n-gram
   fallback**. The LIKE fallback orders by `length(nq)`, *not* bm25 — a known deviation
   from the Python `solve.py::lookup` (report R-009).

4. **`rusqlite::Connection` is `Send` but not `Sync`.** Cross-thread sharing must be
   `Arc<Mutex<Option<Connection>>>`. Never `unsafe impl Sync` — it was deleted in the
   2026-10-12 audit and replaced with `Arc<Mutex<CacheStore>>` in `cache.rs`.

5. **Parsing must not pull in the `regex` crate.** `norm()` and `stem_of()` are
   char-by-char scans, and `PUNCT_CHARS` mirrors the Python `_PUNC` set exactly.
   Touching this changes parity with the Python `exam-lookup` side — `scripts/dump_parity.sh`
   is the gate for that, not a nicety.

## Adding a source

New file `src/source/<name>.rs` implementing `Source` + one `inventory::submit!` line +
`pub mod <name>;` in `source/mod.rs`. No registry code changes — `all_sources()` picks
it up, and CLI / GUI / scheduler all see it. `Source::load` must have no side effects;
writing the index is `IndexBuilder`'s job.

## Engine-only commands

```bash
cargo test -p exam-engine                                   # 108 tests
cargo test -p exam-engine --lib source::                    # one module
cargo bench -p exam-engine --bench perf                     # 6 divan gates (R-PERF)
cargo run -p exam-engine --example smoke_realdata -- <data_root> <db_path>
```

R-PERF budgets: `build_index` ≤ 35 ms, `search_fts` ≤ 2.5 ms, `search_like` ≤ 3.0 ms.
