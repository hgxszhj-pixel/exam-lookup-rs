# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this project is

A Rust rewrite of a Python exam-prep tool (题库 lookup + 问答材料 / Q&A material). The Python project at
`/Users/hgxszhj/x_videos-dowloads/exam-lookup/` is a **read-only data source** — this repo never writes to it
(`banks/*.json` = question banks, `crawl/` = Q&A cards). The engine design is borrowed from
[`newsnext/newsnow`](https://github.com/newsnext/newsnow): link-time auto-registered sources, interval tiers,
cache-first status.

| Crate | Kind | Role |
|---|---|---|
| `exam-engine` | lib | Pure data engine: types, source registry, SQLite index, search, cache, scheduler, file watcher. No GUI, no network. |
| `exam-cli` | bin (clap) | `sources` / `load` / `index` / `search` / `dump` / `cache` / `tick` / `run`. |
| `exam-app` | bin (Dioxus 0.7 desktop) | GUI: 5 pages behind a router. |

## Commands

```bash
# build / test / lint — the acceptance gate. Verified green on this machine:
#   build exit 0 · 129 tests passed (108 engine + 21 app + 0 cli) · clippy 0 warnings
/usr/local/bin/cargo build --workspace
/usr/local/bin/cargo test  --workspace
/usr/local/bin/cargo clippy --workspace --all-targets -- -D warnings

# single test / subset
/usr/local/bin/cargo test -p exam-engine --lib search::tests::fts_hits_chinese_query
/usr/local/bin/cargo test -p exam-engine --lib search::       # one module's tests
/usr/local/bin/cargo test -p exam-engine --lib -- --list      # list all test names
/usr/local/bin/cargo test -p exam-app                         # app is a bin crate; no --lib

# run
/usr/local/bin/cargo run --bin exam-cli -- sources                       # registered sources
/usr/local/bin/cargo run --bin exam-cli -- --data-root <ROOT> index --out questions.db --rebuild
/usr/local/bin/cargo run --bin exam-cli -- search --db questions.db "高空作业" --json
/usr/local/bin/cargo run -p exam-app                                     # GUI (macOS window)

# bench / smoke / parity
/usr/local/bin/cargo bench --bench perf                                  # 6 divan gates
/usr/local/bin/cargo run -p exam-engine --example smoke_realdata -- <ROOT> /tmp/smoke.db
bash scripts/dump_parity.sh <exam-lookup-root> /tmp/exam-parity           # Rust dump vs Python dump
```

`--data-root` is a **global** flag: it goes *before* the subcommand. `load`/`index`/`dump`/`tick`/`run` all
require it and fail fast if it is missing.

### Where the tests live

There is no integration-test directory (the root `tests/fixtures/` is empty and untracked). Every test is an
inline `#[cfg(test)] mod tests` in the module it covers. `exam-engine` has one test module per source file;
`exam-app` has tests only in `state.rs`, `wrongbook.rs`, and `ui/settings.rs` (`mod ssr_tests`); **`exam-cli`
has none** — a green `cargo test` says nothing about CLI behaviour, and `scripts/dump_parity.sh` is the only
thing pinning it.

GUI tests use `dioxus-ssr` instead of a live window: build a `VirtualDom::new_with_props(harness, state)`,
call `rebuild_in_place()`, then `render(&dom)` and assert on the HTML string. The harness **must** be a
capture-free `fn(AppState) -> Element` pointer — that is what `new_with_props` requires.

## Architecture

### Data flow

```
x_videos-dowloads/exam-lookup/   ← read-only Python output
  banks/*.json   crawl/*.json
        │ Source::load(data_root)          ← inventory-registered, no side effects
┌───────▼──────────────────────────────────────────────────┐
│ exam-engine                                              │
│   source/   json_banks → LoadResult{bank_id, questions}  │
│              crawl_cards → LoadResult{bank_id, cards}    │
│   index.rs  LoadResult → SQLite (q / card + 2 FTS tables)│
│   search.rs FTS5 → bm25, fallback LIKE n-gram            │
│   scheduler.rs / cache.rs  Interval tiers + 3-state cache│
│   watcher.rs  notify debounce → rebuild trigger (app)    │
└───────┬──────────────────────────────────────────────────┘
        │
  exam-cli (clap)            exam-app (Dioxus)
```

### `exam-engine` module boundaries (do not blur these)

| Module | Owns | Must NOT |
|---|---|---|
| `types.rs` | `BankId`/`QuestionId` newtypes, `Question`, `CardItem`, `QuestionType` | parse anything |
| `error.rs` | `EngineError` (thiserror) | swallow errors |
| `source/mod.rs` | the `Source` trait, the `Interval` tiers, the inventory registry, `load_json_bounded` | touch SQLite |
| `source/json_banks.rs` | `banks/*.json` → questions | — |
| `source/crawl_cards.rs` | `crawl/` Q&A material → cards | — |
| `index.rs` | `LoadResult` → SQLite rows + FTS tables | parse raw JSON |
| `search.rs` | `SearchQuery` → hits | store results |
| `scheduler.rs` | due-selection, tick loop, failure backoff | parse |
| `cache.rs` | `CacheStatus{Fresh,Stale,Expired}` + `CacheStore` | read source data |
| `parse.rs` | normalization (`norm`, `stem_of`, `cjk_expand`, `parse_options`) | — |

Invariants that hold across the codebase:

- **`Source::load` is pure.** Reading files only; persisting is the caller's job (`IndexBuilder::rebuild`).
- **The index DB is derived data.** Delete and rebuild freely; `banks/` + `crawl/` are the source of truth.
- **Only `CacheStatus::Expired` triggers a reload.** Fresh/Stale return directly.
- **A failing source backs off exponentially** in `Scheduler::tick`: base 5 s, doubling, capped at 300 s
  (`next_backoff_secs`); success resets the attempt counter.
- **Input limits are deliberate, not arbitrary**: `MAX_QUERY_BYTES = 4096` (search.rs) and
  `MAX_JSON_BYTES = 64 MiB` (source/mod.rs) bound untrusted files.

### The source registry

Sources self-register at link time via the `inventory` crate — there is no central list to edit:

```rust
// crates/exam-engine/src/source/<name>.rs
static INSTANCE: MySource = MySource;
impl Source for MySource { fn id(&self) -> &'static str { "..." } /* + display_name, interval, load */ }
inventory::submit!(crate::source::SourceEntry { source: &INSTANCE });
```

`Source` must stay object-safe (`dyn Source`) and `Send + Sync + 'static`. `inventory` is **desktop-only** — it
does not work on wasm (R-005). `Interval` mirrors newsnow's `Time.*` tiers: `Test` 1 s, `Realtime` 2 min,
`Fast` 5 min, `Default` 10 min, `Common` 30 min, `Slow` 60 min.

`json_banks` deliberately skips `answers_*.json` (different schema), `selftest`, and `*.json.bak`.

### SQLite schema (`index.rs`, `SCHEMA_VERSION = 2`)

Five tables: `q` (questions), `q_fts` (FTS5 virtual), `card` (Q&A material), `card_fts` (FTS5 virtual),
`meta` (key/value). The FTS tables use `tokenize = 'unicode61 remove_diacritics 2'`. `IndexBuilder::open`
sets WAL journal mode; `rebuild` = `init_schema` + `truncate` + `populate`.

### Search strategy

1. Exact stem match (`nqstem`) — mirrors Python `solve.py::lookup`'s first attempt.
2. `q_fts MATCH` → ranked by `bm25(q_fts)` (`MatchKind::Fts`).
3. Zero hits → `q.nq LIKE '%…%'` OR-joined per character (`MatchKind::Like`).

CJK has no trigram tokenizer (rusqlite's `bundled` feature lacks the extension), so Chinese is handled by
inserting spaces between characters plus the LIKE fallback (R-001). bm25 ordering differs from Python's LIKE
ordering — a known, accepted deviation (R-009).

### `exam-app` (Dioxus desktop)

- `main.rs` → `dioxus::launch(App)`. `app.rs` provides `AppState` via `use_context_provider`, applies the
  theme to `document.documentElement[data-theme]`, and mounts the router. Global CSS is the `APP_CSS` const
  string in `app.rs`.
- `router.rs` — `Route` enum via `#[derive(Routable)]`. All pages sit under `#[layout(ShellLayout)]`;
  `/` redirects to `/ask`; `/:..segments` is a 404. Routes: `/ask`, `/practice`, `/cards`, `/wrong`,
  `/settings`.
- `state.rs` — `AppState`, the single shared context: `settings: Arc<RwLock<AppSettings>>`,
  `db: Arc<Mutex<Option<Connection>>>`, `wrong_book: WrongBookStore`, `db_status: Arc<RwLock<DbStatus>>`,
  `rebuild_lock: Arc<Mutex<()>>`, `watcher: Arc<Mutex<Option<JoinHandle<()>>>>`,
  `watcher_enabled: Arc<AtomicBool>`. `Connection` is `Send` but **not** `Sync`, so it is wrapped in
  `Arc<Mutex<Option<Connection>>>` to satisfy the `Clone` bound `use_context_provider` requires.
- **Sharing model: Dioxus context, not signals.** `AppState` is provided once in `App` and read with
  `use_context::<AppState>()`; each page keeps its *own* ephemeral state in local `use_signal`s (query text,
  hit list, current question index). Do not reach for signals to share cross-page state.
- `ui/` — one file per page: `shell.rs` (nav + DB status badge + help bar), `ask.rs` (live keyword search),
  `practice.rs` (drill + grading + writes wrong answers), `cards.rs` (Q&A material), `wrong.rs` (wrong-answer
  book; exports JSON to `~/Desktop/exam-wrong.json`), `settings.rs` (theme / data root / db path /
  auto-rebuild / rebuild button).
- `wrongbook.rs` — `WrongBook` persisted to `~/Library/Application Support/exam-lookup-rs/wrong.json`
  (`dirs::data_dir()`), deduped by question id. Settings live in
  `~/Library/Application Support/exam-lookup-rs/settings.json` (`dirs::config_dir()`).

**The GUI does not use `Scheduler` or `CacheStore`.** It touches the engine only through `search`,
`search_cards`, `watch`, and `IndexBuilder::rebuild`. GUI refresh is driven by the `notify`-based
`DataRootWatcher`; the interval scheduler/cache tier is CLI-only (`tick` / `run` / `cache`).

Rebuild concurrency: `rebuild_index` takes `rebuild_lock.try_lock()` and returns `Err("已有重建在进行")`
immediately rather than blocking the UI thread, because three things can trigger a rebuild at once — the
Settings button, the watcher thread, and bootstrap. `ensure_watcher()` is idempotent and will *not* follow a
changed `data_root`; `sync_watcher(enabled)` is what stops and restarts it onto the new path.

### `exam-cli`

`--data-root` is global and required by most subcommands. `dump` writes
`{source_id: {bank_id: {meta, questions[]}}, "_meta": {total_questions, schema}}` — that is the contract
`scripts/dump_parity.sh` diffs against Python's `qbank.py dump` (threshold: ≤ 1 % diff).

## Gotchas

- **Never run bare `cargo` on this machine.** A shell hook rewrites it and can return exit 0 with no output.
  Always use the absolute `/usr/local/bin/cargo` and check the output is non-empty.
- **The committed tree is not rustfmt-clean, and the working tree already carries the fix.** Local
  rustfmt 1.10 (`style_edition` 2024) reformats all 27 `.rs` files; `cargo fmt --all -- --check` fails at
  HEAD but passes in the working tree, which holds that reformat as an uncommitted diff. Do not treat it as
  your edit, do not revert it, and do not let it ride along in an unrelated commit.
- **Dioxus is not pinned.** `crates/exam-app/Cargo.toml` says `version = "0.7.9"` (a caret range) and the
  lockfile resolves **0.7.10**. README / R-004 claim `=0.7.9` pinning — that claim is stale.
- **No `rust-toolchain.toml` on `main`** (it exists only on the CI/topic branches), so fmt/clippy behaviour is
  not reproducible across machines.
- **`default_data_root()` hardcodes `/Users/hgxszhj/x_videos-dowloads/exam-lookup`** (`state.rs:90`) — a
  developer-local absolute path baked into the shipped default; non-portable to any other machine.
- **`cargo test` compiles examples but never runs them**, so `smoke_realdata` (the only consumer of the real
  1760-question data root) sits outside test coverage. Run it explicitly.
- **`block v0.1.6` future-incompat notice** prints on every cargo command. Expected noise, not a regression.
- **Git layout is unusual.** `origin/HEAD` points at `audit-fix-2026-10-12`, not `main`; `main` sits at the
  merged PR #1, while newer work lives on topic branches under `.claude/worktrees/`. A worktree created from
  `origin/HEAD` therefore lands on the audit-fix base, **not** on `main` — check `git log --oneline` in the
  worktree before assuming you have the current tree.
- **Machine-level git limits**: the GitHub OAuth token lacks the `workflow` scope, so any push touching
  `.github/workflows` is rejected (put workflow commits last); and the network to github.com is flaky — use
  `git ls-remote` to confirm a push landed rather than trusting a truncated `git push` exit code.

## Where the docs live

- `README.md` — project overview, phase table, data contract for `banks/<name>.json`.
- `HANDOFF.md` — current state, phase log, key-file index. **Read this first** in a new session.
- `docs/architecture.md`, `docs/engine-design.md`, `docs/port-from-python.md` — design deep-dives.
- `docs/reports/R-*.md` — one report per decided issue (search ranking deviations, caching, coverage, perf
  baselines). `docs/plans/` holds dated implementation plans.
