# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this project is

A Rust rewrite of a Python exam-prep tool (题库 lookup + 问答材料 / Q&A material). The Python
project at `/Users/hgxszhj/x_videos-dowloads/exam-lookup/` is a **read-only data source** —
this repo never writes to it. The engine design is borrowed from
[`newsnext/newsnow`](https://github.com/newsnext/newsnow) (glob-registered sources, interval
tiers, cache-first status).

Everything is a single Rust workspace with three crates:

| Crate | Kind | Role |
|---|---|---|
| `exam-engine` | lib | Pure data engine: types, source registry, SQLite index, search, cache, scheduler, file watcher. No GUI, no network. |
| `exam-cli` | bin (clap) | `sources` / `load` / `index` / `search` / `dump` / `cache` / `tick` / `run`. |
| `exam-app` | bin (Dioxus 0.7 desktop) | GUI: 5 pages behind a router. |

## Commands

```bash
# build / test / lint  (all three are the acceptance gate)
cargo build --workspace
cargo test  --workspace                        # 129 tests: 108 engine + 21 app + 0 cli
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all

# single test / subset
cargo test -p exam-engine --lib search::tests::fts_hits_chinese_query
cargo test -p exam-engine --lib search::       # one module's tests
cargo test -p exam-app                         # the app crate is a bin; no --lib
cargo test -p exam-engine --lib -- --list      # list all test names

# run
cargo run --bin exam-cli -- sources             # list registered sources
cargo run --bin exam-cli -- --data-root <ROOT> load --source json_banks
cargo run --bin exam-cli -- --data-root <ROOT> index --out questions.db --rebuild
cargo run --bin exam-cli -- search --db questions.db "高空作业" --json
cargo run -p exam-app                           # GUI (macOS .app window)

# bench / smoke / parity
cargo bench --bench perf                       # 6 divan gates (see perf budget below)
cargo run -p exam-engine --example smoke_realdata -- <ROOT> /tmp/smoke.db
bash scripts/dump_parity.sh <exam-lookup-root> /tmp/exam-parity
```

`--data-root` is a **global** flag: it must come *before* the subcommand. `load`/`index`/`dump`/`tick`/`run`
all require it and fail fast if it does not exist.

### Where the tests live

There is no `tests/` directory — every test is an inline `#[cfg(test)] mod tests` in the module it
covers. `exam-engine` has one test module per source file; `exam-app` has tests only in `state.rs`,
`wrongbook.rs`, and `ui/settings.rs` (`mod ssr_tests`); `exam-cli` has none.

The GUI tests use `dioxus-ssr` rather than a live window: build a `VirtualDom` with
`VirtualDom::new_with_props(harness, state)`, call `rebuild_in_place()`, then `render(&dom)` and assert
on the HTML string. The harness **must** be a plain `fn(AppState) -> Element` (a capture-free fn
pointer) — that is what `new_with_props` requires.

## Architecture

### Data flow

```
x_videos-dowloads/exam-lookup/   ← read-only Python output
  banks/*.json  answers_*.json  crawl/问答*.json
        │ Source::load(data_root)          ← inventory-registered, no side effects
┌───────▼──────────────────────────────────────────────────┐
│ exam-engine                                              │
│   source/  json_banks → LoadResult{bank_id, questions}  │
│             crawl_cards → LoadResult{bank_id, cards}     │
│   index.rs  LoadResult → SQLite (q / card + 2 FTS tables)│
│   search.rs FTS5 → bm25, fallback LIKE n-gram           │
│   scheduler.rs / cache.rs  Interval tiers + 3-state cache│
│   watcher.rs  notify debounce → rebuild trigger (app)   │
└───────┬──────────────────────────────────────────────────┘
        │
  exam-cli (clap)            exam-app (Dioxus)
```

### `exam-engine` module boundaries (do not blur these)

| Module | Owns | Must NOT |
|---|---|---|
| `types.rs` | `BankId`/`QuestionId` newtypes, `Question`, `CardItem`, `QuestionType` | parse anything |
| `error.rs` | `EngineError` (thiserror) | swallow errors |
| `source/` | read JSON → `Vec<LoadResult>` | touch SQLite |
| `index.rs` | `LoadResult` → SQLite rows + FTS | parse raw JSON |
| `search.rs` | `SearchQuery` → hits | store results |
| `scheduler.rs` | `Interval` tiers, due-selection, tick loop | parse |
| `cache.rs` | `CacheStatus{Fresh,Stale,Expired}` + `CacheStore` | read source data |
| `parse.rs` | normalization helpers (`norm`, `stem_of`, `cjk_expand`, `parse_options`) | — |

Invariants that hold across the codebase:

- **`Source::load` is pure.** Reading files only; persisting is the caller's job (`IndexBuilder::rebuild`).
- **`index.sqlite` is derived data.** Delete and rebuild freely; `banks/` + `crawl/` are the source of truth.
- **Only `CacheStatus::Expired` triggers a fetch.** Fresh/Stale return directly.
- **A failing source backs off exponentially** in `Scheduler::tick`: `5, 10, 20, 40, 80, 160, 300` s
  (`next_backoff_secs`), then caps. Success resets `attempts` to 0.

### The source registry

Sources self-register at link time via the `inventory` crate — no central list to edit:

```rust
// crates/exam-engine/src/source/<name>.rs
pub struct MySource;
impl Source for MySource { fn id(&self) -> &'static str { "..." } /* + display_name, interval, load */ }
inventory::submit!(SourceEntry { source: &MySource as &dyn Source });
```

`Source` must stay object-safe (`dyn Source`), `Send + Sync + 'static`. `inventory` is **desktop-only** —
it does not work on wasm (R-005).

`Interval` mirrors newsnow's `Time.*` tiers: `Test` 1s, `Realtime` 2min, `Fast` 5min, `Default` 10min,
`Common` 30min, `Slow` 60min.

### SQLite schema (`index.rs`, `SCHEMA_VERSION = 2`)

Five tables: `q` (questions), `q_fts` (FTS5 virtual), `card` (Q&A material), `card_fts` (FTS5 virtual),
`meta` (key/value). `q_fts` and `card_fts` use `tokenize = 'unicode61 remove_diacritics 2'`.
`IndexBuilder::open` sets WAL journal mode. `rebuild` = `init_schema` + `truncate` + `populate`.

### Search strategy

1. Exact stem match (`nqstem`) — mirrors Python `solve.py::lookup` first attempt.
2. `q_fts MATCH` → ranked by `bm25(q_fts)` (`MatchKind::Fts`).
3. Zero hits → `q.nq LIKE '%…%'` OR-joined per character (`MatchKind::Like`).

CJK has no trigram tokenizer (rusqlite's `bundled` feature lacks the extension), so Chinese is handled by
inserting spaces between characters plus the LIKE fallback (R-001). bm25 ordering differs from Python's
LIKE ordering — a known, accepted deviation (R-009).

Query length is capped at `MAX_QUERY_BYTES = 4096`; JSON files at `MAX_JSON_BYTES = 64 MiB` — both are
defense-in-depth limits from the 2026-10-12 audit round, not arbitrary.

### `exam-app` (Dioxus desktop)

- `main.rs` → `dioxus::launch(App)`. `app.rs` provides `AppState` via `use_context_provider`,
  applies the theme to `document.documentElement[data-theme]`, and mounts the router. Global CSS lives
  in `APP_CSS` in `app.rs` as a `const` string.
- `router.rs` — `Route` enum via `dioxus_router`'s `#[derive(Routable)]`. All pages sit under a
  `#[layout(ShellLayout)]`; `/` redirects to `/ask`; `/:..segments` is a 404.
  Routes: `/ask`, `/practice`, `/cards`, `/wrong`, `/settings`.
- `state.rs` — `AppState`, the single shared context. Fields: `settings: Arc<RwLock<AppSettings>>`,
  `db: Arc<Mutex<Option<Connection>>>`, `wrong_book: WrongBookStore`,
  `db_status: Arc<RwLock<DbStatus>>`, `rebuild_lock: Arc<Mutex<()>>`,
  `watcher: Arc<Mutex<Option<JoinHandle<()>>>>`, `watcher_enabled: Arc<AtomicBool>`.
  `Connection` is `Send` but **not** `Sync`, so it is wrapped in `Arc<Mutex<Option<Connection>>>` to
  satisfy the `Clone` bound that `use_context_provider` requires.
- **Sharing model: Dioxus context, not signals.** `AppState` is provided once in `App` and read with
  `use_context::<AppState>()`; each page keeps its *own* ephemeral state in local `use_signal`s
  (query text, hit list, current question index). Do not reach for signals to share cross-page state.
- `ui/` — one file per page: `shell.rs` (nav + `DbStatusBadge` + `HelpBar`), `ask.rs` (live keyword
  search, limit 16), `practice.rs` (drill + grading + writes wrong answers), `cards.rs` (Q&A material
  via `search_cards`, limit 32), `wrong.rs` (wrong-answer book; exports JSON to `~/Desktop/exam-wrong.json`),
  `settings.rs` (theme / data root / db path / auto-rebuild / rebuild button).
- `wrongbook.rs` — `WrongBook` persisted to `~/Library/Application Support/exam-lookup-rs/wrong.json`
  (`dirs::data_dir()`), deduped by question id.

Settings live in `~/Library/Application Support/exam-lookup-rs/settings.json` (`dirs::config_dir()`);
default `data_root` is the absolute Python path, default `db_path` is `questions.db` in the cwd.

**The GUI does not use `Scheduler` or `CacheStore`.** It only touches the engine through `search`,
`search_cards`, `watch`, and `IndexBuilder` (for `rebuild_index`). Refresh in the GUI is driven by the
`notify`-based `DataRootWatcher`, not by the interval scheduler — the scheduler/cache tier is
CLI-only (`tick` / `run` / `cache`).

Rebuild concurrency: `rebuild_index` takes `rebuild_lock.try_lock()` and returns `Err("已有重建在进行")`
immediately rather than blocking the UI thread, because three things can trigger a rebuild at once —
the Settings button, the watcher thread, and bootstrap.

The watcher itself is a `notify` debounce (300 ms) running on a background thread that consumes
`rx.recv_timeout(500ms)` and calls `rebuild_index`. `ensure_watcher()` is idempotent, so it will *not*
follow a changed `data_root` — that is what `sync_watcher(enabled)` is for: on `data_root` change it
stops and restarts the watcher so it listens to the new path.

### `exam-cli`

`--data-root` is global and required by most subcommands. `dump` writes a JSON file shaped
`{source_id: {bank_id: {meta, questions[]}}, "_meta": {total_questions, schema}}` — this is the
contract that `scripts/dump_parity.sh` diffs against Python's `qbank.py dump`.

## Gotchas

- **`cargo fmt` reformats the whole repo.** The committed code was formatted with an older rustfmt;
  the local rustfmt 1.10 (style edition 2024) reorders `pub use` groups and `pub mod` lines, producing
  a ~28-file cosmetic diff. `cargo fmt --check` therefore fails on the committed tree. The main
  checkout currently *already* carries that reformat as an uncommitted change — do not treat it as
  your edit, and do not reformat files outside the scope of your task.
- **Dioxus is not pinned.** `crates/exam-app/Cargo.toml` says `version = "0.7.9"` (a caret range), and
  the lockfile resolves **0.7.10**. README/R-004 claims `=0.7.9` pinning; that claim is stale.
- **No `rust-toolchain.toml` on `main`.** It exists only on the CI branches (pinning `1.99.1` with
  `rustfmt` + `clippy`), so fmt/clippy behaviour is not reproducible across machines today.
- **`exam-cli` has zero tests.** Engine and app are well covered; CLI behaviour is only pinned by
  `scripts/dump_parity.sh` against the Python implementation.
- **`.claude/` is gitignored.** Agent worktrees live under `.claude/worktrees/` and are untracked —
  they will not show up in `git status` and must not be committed.
- **`practice.rs` bypasses the engine.** It runs raw SQL
  (`SELECT id,src,question,answer FROM q LIMIT 20`) through `state.conn()` instead of
  `exam_engine::search`, which couples the GUI directly to the `q` table schema. A column rename in
  `index.rs` breaks the practice page with no compile error. Keep this in mind before touching the
  schema.
- **The settings round-trip test does not touch the real config dir.** `settings.json` lives under
  `dirs::config_dir()`, which is not redirectable in tests, so the round-trip test only exercises the
  internal `RawSettings` serde layer — not actual save/load. Do not read it as proof that persistence
  works.
- **Errors are typed at the library boundary.** `EngineError` (thiserror) inside `exam-engine`,
  `anyhow::Result` in the app/CLI layers. Never flatten a typed error into a string
  (`anyhow!("{}", e)`) — it destroys `downcast_ref` and the repo has been bitten by this before.
- **`git commit` does not actually run clippy or tests here.** The global `core.hooksPath` points at
  `~/.git-hooks`, whose `pre-commit` delegates to lefthook — but lefthook is not installed and this
  repo has no `.lefthook.yml`, so the hook prints "Can't find lefthook in PATH" and exits 0. The
  Rust gate that actually contains clippy + tests lives in `~/.git-hooks/pre-commit-user`, which is not
  wired into the hooks path. Run the three acceptance commands yourself before committing.
- **Local `cargo` may be rewritten by the `rtk` hook.** For verification runs, use the absolute path
  `/usr/local/bin/cargo` and confirm the output is non-empty rather than trusting the exit code alone.
- **The external data source is not in this repo.** `banks/` and `crawl/` live under
  `/Users/hgxszhj/x_videos-dowloads/exam-lookup/`. Anything that needs real data (the smoke example,
  the parity script, E2E) needs that path, and it is not guaranteed to be present.

## Performance budget (`docs/reports/R-PERF.md`)

`cargo bench --bench perf` locks six regressions: `build_index`, `search_fts`, `search_like`,
`search_cards_fts`, `load_json_banks`, `load_crawl_cards`. Thresholds: build_index ≤ 35 ms,
search_fts ≤ 2.5 ms, search_like ≤ 3.0 ms. Numbers must not regress before a release.

## Where the design decisions live

- `docs/architecture.md` — data flow, crate boundaries, module boundary table, invariants.
- `docs/engine-design.md` — the newsnow → Rust mapping and the rejected alternatives
  (`inventory` vs `linkme`, native AFIT vs `async-trait`, FTS5 vs Tantivy).
- `docs/port-from-python.md` — per-file mapping of the Python source, including what was
  deliberately **not** ported (crawlers, anti-bot, PDF/HTML parsing — R-002/R-007).
- `docs/reports/R-*.md` — the numbered decision records. `R-001` (CJK search), `R-002` (doc parsing),
  `R-006` (wrong-book persistence), `R-007` (network/anti-bot: not migrated), `R-009` (ranking
  deviation vs Python), `R-PERF` (budgets), `R-015` (dump parity result).
- `HANDOFF.md` — session-to-session state, phase log, and the acceptance commands.
- `docs/plans/` — dated implementation plans (audit round, watcher integration).
