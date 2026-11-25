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
| `exam-cli` | bin (clap) | 9 subcommands: `sources` / `load` / `index` / `search` / `dump` / `dump-cards` / `cache` / `tick` / `run`. |
| `exam-app` | bin (Dioxus 0.7 desktop) | GUI: 5 pages behind a router. |

## Commands

```bash
# build / test / lint — the acceptance gate. Verified green on this machine at commit 9386e82:
#   build exit 0 · 309 tests passed (engine 205 + app 91 + cli 13) · clippy 0 warnings · fmt exit 0
/usr/local/bin/cargo build --workspace
/usr/local/bin/cargo test  --locked --workspace
/usr/local/bin/cargo clippy --locked --workspace --all-targets -- -D warnings
/usr/local/bin/cargo fmt --all -- --check

# single test / subset
/usr/local/bin/cargo test -p exam-engine --lib search::tests::fts_hits_chinese_query
/usr/local/bin/cargo test -p exam-engine --lib search::       # one module's tests
/usr/local/bin/cargo test -p exam-app                         # app is a bin crate; no --lib

# run
/usr/local/bin/cargo run --bin exam-cli -- sources                       # registered sources
/usr/local/bin/cargo run --bin exam-cli -- --data-root <ROOT> index --out questions.db --rebuild
/usr/local/bin/cargo run --bin exam-cli -- search --db questions.db "高空作业" --json
/usr/local/bin/cargo run -p exam-app                                     # GUI (macOS window)

# bench / smoke / parity / recall
/usr/local/bin/cargo bench --locked -p exam-engine --bench perf          # 6 divan gates
/usr/local/bin/cargo run -p exam-engine --example smoke_realdata -- <ROOT> /tmp/smoke.db
bash scripts/dump_parity.sh <exam-lookup-root> /tmp/exam-parity           # Rust dump vs Python dump
python3 scripts/recall_diff.py --data-root <exam-lookup-root> --out-dir /tmp/recall   # 检索召回差分
```

`--data-root` is a **global** flag (`clap` `global = true`): it goes *before* the subcommand, but clap accepts it
after too. `load`/`index`/`dump`/`dump-cards`/`tick`/`run` all require it and fail fast with
`--data-root <DIR> is required for \`<sub>\`` if it is missing.

### Where the tests live

**309 tests total: engine 205 / app 91 / cli 13 — 0 `#[ignore]`.** Recount with
`cargo test --locked --workspace`; the per-module split below is a snapshot of one commit, not a promise.

- **Inline** `#[cfg(test)] mod tests` in the module each test covers — engine: 12 files (`index` 31, `parse` 25,
  `search` 28, `cache` 19, `scheduler` 17, `types` 12, `source/*` 35, `perf_budget` 29, `watcher` 6, `error` 3);
  app: 13 files (`state` 30, `wrongbook` 12, `ui/practice` 19, `atomic_write` 4, `background` 4,
  `ui/dedup_guard` 7, `ui/common` 3, `ui/settings` 3, `ui/ask` 3, `ui/cards` 3, `ui/ssr_dump` 1, `ui/wrong` 1,
  `app` 1).
  (`search`/`parse`/`ui/practice` 的数里含 `proptest!` 生成的用例 —— 按 `#[test]` 属性数会少算。)
- **Integration** tests live in `crates/exam-cli/tests/cli_integration.rs` (13 tests) — the CLI's only coverage.
  They drive the real binary's argument handling (`--data-root` spellings normalise to one absolute path, missing
  `--data-root` fails loudly, `sources` lists every registered source, `dump` emits the expected top-level keys).

GUI tests use `dioxus-ssr` instead of a live window: build a `VirtualDom::new_with_props(harness, state)`, call
`rebuild_in_place()`, then `render(&dom)` and assert on the HTML string. The harness **must** be a capture-free
`fn(AppState) -> Element` pointer — that is what `new_with_props` requires (Dioxus 0.7 constraint).

**SSR does not dispatch DOM events** — so `onclick` bodies never run in a test. That is why the
background-thread half of a click lives in `background.rs` (`run_in_background`) instead of inline in the
handler: it is the part we own, and it *is* covered. The dispatch half needs a real desktop event loop
(R-062 §4).

**Property tests**: `proptest` is a **dev-dependency only** (it must never appear in the shipped dependency
graph). The pure functions (`norm` / `stem_of` / `cjk_expand` / `build_fts_term` / `escape_like` / `is_correct`)
have `proptest!` blocks asserting *shapes* (idempotence, no character loss, SQL round-trip), because the
table-driven tests only pin known inputs. Two gotchas when writing them: a `///` doc comment inside a
`proptest!` block breaks the macro's `#[test] fn` pattern match (use `//`), and every item in the block must be a
test fn — helper functions have to live **outside** the block.

## Architecture

### Data flow

```
x_videos-dowloads/exam-lookup/   ← read-only Python output (banks/*.json, crawl/*.json)
        │ Source::load(data_root)          ← inventory-registered, no side effects
        ▼
   exam-engine   source/  json_banks → questions · crawl_cards → cards
                 index.rs  LoadOutcome → SQLite (q / card + 2 FTS 表)
                 search.rs FTS5 → bm25, fallback LIKE n-gram
                 scheduler.rs / cache.rs  Interval 档位 + 3 态 cache
                 watcher.rs  notify debounce → rebuild trigger (app)
        │
   exam-cli (clap)            exam-app (Dioxus)
```

### `exam-engine` module boundaries (do not blur these)

| Module | Owns | Must NOT |
|---|---|---|
| `types.rs` | `BankId`/`QuestionId` newtypes, `Question`, `CardItem`, `QuestionType`, `BankOption` | parse anything |
| `error.rs` | `EngineError` (thiserror) + `EngineError::from_source` (keeps the typed cause as `source()`) | swallow errors |
| `source/mod.rs` | the `Source` trait, the `Interval` tiers, the inventory registry, `load_json_bounded` | touch SQLite |
| `source/json_banks.rs` | `banks/*.json` → questions | — |
| `source/crawl_cards.rs` | `crawl/` Q&A material → cards (`_src` → `CardItem.source_note`) | — |
| `index.rs` | `LoadOutcome`/`LoadResult` → SQLite rows + FTS tables | parse raw JSON |
| `search.rs` | `SearchQuery` → hits (`search` / `search_cards`) | store results |
| `scheduler.rs` | due-selection, tick loop, failure backoff | parse |
| `cache.rs` | `CacheStatus{Fresh,Stale,Expired}` + `CacheStore` | read source data |
| `parse.rs` | normalization (`norm`, `stem_of`, `join_answer_text`, `cjk_expand`) | parse options(选项走结构化字段) |
| `perf_budget.rs` / `watcher.rs` | perf budgets + the gate that asserts them; `DataRootWatcher` | — |

Invariants that hold across the codebase:

- **`Source::load` is pure** — reading files only; persisting is the caller's job (`IndexBuilder::rebuild`). It
  returns `Result<LoadOutcome, EngineError>`, where `outcome.issues` holds **per-file** failures (non-fatal) and
  `Err` means the source as a whole is unusable.
- **The index DB is derived data.** Delete and rebuild freely; `banks/` + `crawl/` are the source of truth.
- **Only `CacheStatus::Expired` triggers a reload.** Fresh/Stale return directly.
- **A failing source backs off exponentially** in `Scheduler::tick`: base 5 s, doubling, capped at 300 s
  (`next_backoff_secs`); success resets the attempt counter.
- **Input limits are deliberate, not arbitrary**: `MAX_QUERY_BYTES = 4096` (`search.rs`) and
  `MAX_JSON_BYTES = 64 MiB` (`source/mod.rs`) bound untrusted input.
- **Typed errors stay downcastable.** `EngineError::from_source(msg, e)` keeps the original error as `source()`,
  so `downcast_ref` can find it again. `EngineError::other(format!("{e}"))` flattens it into a string — the type
  is lost at that step and no later wrapping brings it back. Use `from_source` whenever the cause matters.
- **There is no `tokio` in this workspace** — zero tokio in any `Cargo.toml`, zero `#[tokio::test]`. The
  scheduler tick loop is a blocking std-thread loop (`scheduler.rs::run_loop_for`, `std::thread::sleep` between
  ticks); a failing source is recorded as an issue while the other sources continue.

### The source registry

Sources self-register at link time via the `inventory` crate — there is no central list to edit:

```rust
// crates/exam-engine/src/source/<name>.rs
static INSTANCE: MySource = MySource;
impl Source for MySource { fn id(&self) -> &'static str { "..." } /* + display_name, interval, load */ }
inventory::submit!(crate::source::SourceEntry { source: &INSTANCE });
```

Two sources are registered: `json_banks` and `crawl_cards`. `Source` must stay object-safe (`dyn Source`) and
`Send + Sync + 'static`. `inventory` is **desktop-only** — it does not work on wasm (R-005); the wasm-safe
alternative would be `linkme`. `Interval` (defined in `source/mod.rs`, not `types.rs`) mirrors newsnow's `Time.*`
tiers: `Test` 1 s, `Realtime` 2 min, `Fast` 5 min, `Default` 10 min, `Common` 30 min, `Slow` 60 min.
`json_banks` deliberately skips `answers_*.json` (different schema — the Python side already merged answers in),
`selftest`, and `*.json.bak`.

### SQLite schema (`index.rs`, `SCHEMA_VERSION = 5`)

Five steady-state tables: `q` (questions), `q_fts` (FTS5 virtual), `card` (Q&A material), `card_fts` (FTS5 virtual),
`meta` (key/value). The FTS tables use `tokenize = 'unicode61 remove_diacritics 2'`. `IndexBuilder::open` sets WAL
journal mode; `rebuild` = `init_schema` + `truncate` + `populate` inside **one transaction**, so a failed rebuild
rolls back and leaves the old index intact. `q_migrate` / `card_migrate` are transient migration helpers (copied
into, renamed over `q`/`card`), not part of the steady-state schema.

Two columns were added after v1 and are why the version keeps moving: `card.source_note` (v4 — the crawl `_src`
attribution, kept in **its own field** so it never pollutes the `tags` classification namespace) and `q.options`
(v5 — the option texts as JSON). v5 matters: before it, `Question.options` was silently dropped at index time and
the practice page could only ever show A/B/C/D (R-049).

### Search strategy

1. Exact stem match on `nqstem` — mirrors Python `solve.py::lookup`'s first attempt.
2. `q_fts MATCH` → ranked by `bm25(q_fts)` (`MatchKind::Fts`).
3. Zero hits → `q.nq LIKE '%…%'` (`MatchKind::Like`), scored with the `-1000.0` sentinel so it always sorts below
   any bm25 hit.

CJK has no trigram tokenizer (rusqlite's `bundled` feature lacks the extension, R-001), so Chinese is handled by
inserting spaces between characters (`parse::cjk_expand`) plus the LIKE fallback. bm25 ordering differs from
Python's LIKE ordering — a known, accepted deviation (R-009).

### The retrieval baseline (R-009 is measured now, not just "accepted")

`scripts/recall_diff.py` diffs Rust `exam-cli search` against Python `solve.py::lookup` over 960 generated
queries. The verdict in `docs/reports/R-044-search-recall-diff.md`: **0 recall defects** ("present in the corpus,
but Rust found nothing") in both the `mirror` and `full` rounds; all 601 differences are explained as R-009-class
(Rust has no score floor, so it recalls wider; ordering differs). The script also **quantified R-033**: 275 / 1571
= **17.5 %** of the corpus has CJK adjacent to ASCII, and 33 of the 120 `mixed_token` queries never get their
expected question into the top-N. Quote that 17.5 % when someone asks how bad the CJK tokenisation is — it is a
measurement now, not a worry. Re-run with `python3 scripts/recall_diff.py --data-root <root> --out-dir <dir>`;
the per-query JSON (10 MB+) lands in `--out-dir`, never in the repo.

### `exam-app` (Dioxus desktop)

- `main.rs` → `dioxus::launch(App)`. `app.rs` provides `AppState` via `use_context_provider`, applies
  the theme to `document.documentElement[data-theme]`, and mounts the router. Global CSS = the `APP_CSS` const.
- `router.rs` — `Route` enum via `#[derive(Routable)]`. All pages sit under `#[layout(ShellLayout)]`; `/`
  redirects to `/ask`; `/:..segments` is a 404. Routes: `/ask`, `/practice`, `/cards`, `/wrong`, `/settings`.
- `state.rs` — `AppState`, the single shared context: `settings: Arc<RwLock<AppSettings>>`,
  `db: Arc<Mutex<Option<Connection>>>`, `wrong_book: WrongBookStore`, `db_status: Arc<RwLock<DbStatus>>`,
  `rebuild_lock: Arc<Mutex<()>>`, `watcher: Arc<Mutex<Option<WatcherSlot>>>`,
  `watcher_enabled: Arc<AtomicBool>`. `Connection` is `Send` but **not** `Sync`, so it is wrapped in
  `Arc<Mutex<Option<Connection>>>` to satisfy the `Clone` bound `use_context_provider` requires.
- **Sharing model: Dioxus context, not signals.** `AppState` is provided once in `App` and read with
  `use_context::<AppState>()`; each page keeps its *own* ephemeral state in local `use_signal`s (query text, hit
  list, current question index). Do not reach for signals to share cross-page state.
- `ui/` — one file per page: `shell.rs` (nav + DB status badge + help bar), `ask.rs` (live keyword search),
  `practice.rs` (drill + grading + writes wrong answers), `cards.rs` (Q&A material), `wrong.rs` (wrong-answer
  book; exports JSON to `~/Desktop/exam-wrong.json`), `settings.rs` (theme / data root / db path / auto-rebuild /
  rebuild button).
- `ui/common.rs` — shared UI plumbing: `SearchExecutor` (250 ms debounce + runs the query on a background OS
  thread, results come back to the UI thread via a `oneshot`) and `DbStatusBanner` (the "DB not ready" hint). Both
  `ui/ask.rs` and `ui/cards.rs` use them; search must not run on the UI thread.
- `atomic_write.rs` — `write_atomic(path, bytes)`: temp file in the same directory, then rename over the target,
  so a crash never truncates the file in place. Used by `state.rs` (settings) and `wrongbook.rs`.
- `wrongbook.rs` — `WrongBook` persisted to `~/Library/Application Support/exam-lookup-rs/wrong.json`
  (`dirs::data_dir()`), deduped by question id. Settings live in
  `~/Library/Application Support/exam-lookup-rs/settings.json` (`dirs::config_dir()`).
- `default_data_root()` is **derived, not hardcoded**: `EXAM_LOOKUP_DATA_ROOT` (if set and non-empty) wins,
  otherwise it is `<home>/x_videos-dowloads/exam-lookup` via `dirs::home_dir()`. The old hardcoded developer path
  is gone.

**The GUI does not use `Scheduler` or `CacheStore`** (zero references in `crates/exam-app/`). It touches the engine
only through `search`, `search_cards`, `watch`, and `IndexBuilder::rebuild`. GUI refresh is driven by the
`notify`-based `DataRootWatcher` (300 ms debounce); the interval scheduler/cache tier is CLI-only
(`tick` / `run` / `cache`).

Rebuild concurrency: `rebuild_index` takes `rebuild_lock.try_lock()` and returns
`Err(RebuildError::RebuildInProgress)` immediately rather than blocking the UI thread, because three things can
trigger a rebuild at once — the Settings button, the watcher thread, and bootstrap. The error is **typed**
(thiserror enum `RebuildError`, with `#[source]` for the underlying cause); `classify_rebuild_result` maps it to
`RebuildOutcome::{Rebuilt, Skipped, Failed}` — never branch on the error *text*. `ensure_watcher()` is idempotent
and will *not* follow a changed `data_root`; `sync_watcher(enabled)` restarts it onto the new path.

### `exam-cli`

`--data-root` is global and required by most subcommands. `dump` writes
`{source_id: {bank_id: {meta, questions[]}}, "_meta": {total_questions, schema}}` — that is the contract
`scripts/dump_parity.sh` diffs against `scripts/dump_banks.py`'s output, **threshold 0 %** (exact match;
`PARITY_THRESHOLD=1.0` only if you really want tolerance). `dump-cards` does the same for the card
corpus (`crawl/*问答*.json`), diffed against `scripts/dump_cards.py`; the gate then compares the
**merged answers** (Python re-merges from `answers_*.json`, Rust reads them already baked into
`banks/`) as a third dimension. So the gate covers **three dimensions** — questions, cards, merged
answers — in 6 steps, and it runs its own self-test **first**: a green gate that cannot go red proves
nothing.

**Exit codes are part of the contract**: `index` exits non-zero when the index ends up with **zero questions**,
and `tick` / `run` exit non-zero when any source reports an error. A command that did not do its job must not
report success — otherwise `exam-cli index … && exam-cli search …` passes on an empty index.

## Repo conventions (the tracker)

This repo does **not** use GitHub Issues. `docs/agents/issue-tracker.md` is the single entry point; read it before
picking up work.

- **Tickets** live inside `docs/plans/<YYYY-MM-DD>-<topic>.md` and are numbered `T<n>` in the file (`T1`, `T4a`, …).
- **Findings / reports** are `docs/reports/R-<NNN>-<slug>.md` — three-digit IDs that increment and are **never
  reused**. (Gaps `R-014` / `R-018` / `R-020` never existed; do not backfill them.)
- **A ticket closes only when its acceptance criteria were actually RUN** — the status literal in the plan file
  must be backed by a real command whose output you saw. Anything touching a gate / judgement script needs a "can
  make it red" case verified with rc ≠ 0. Plus: the change is merged and `cargo test --locked --workspace` is green.
- `HANDOFF.md` is the **first thing to read in a new session** — current state table, phase log, and the honest
  list of what is *not* done. Its branch/commit pointers can lag; trust `git log` over the prose.

## Gotchas

- **Never run bare `cargo` on this machine.** A shell hook rewrites it and can return exit 0 with no output.
  Always use the absolute `/usr/local/bin/cargo` and check the output is non-empty.
  **这条只管你在会话里敲的命令** —— 改写发生在 shell hook 里(只拦会话里输入的命令行)。
  仓库脚本(`scripts/dump_parity.sh` 等)里写普通 `cargo` 是**故意的**:脚本要能在别的机器、
  别的 CI 上跑,写死本机绝对路径反而跑不了。跑脚本时直接 `bash scripts/dump_parity.sh …`,
  不要把脚本里的 `cargo` 改成绝对路径。
- **The tree is rustfmt-clean and the toolchain is pinned.** Commit `e22734a` ("全仓 cargo fmt") reformatted the
  whole repo, so `cargo fmt --all -- --check` now exits 0 — there is no uncommitted reformat diff to preserve or
  revert. `rust-toolchain.toml` pins channel `1.99.1` (components `rustfmt` + `clippy`, profile `minimal`) so
  CI's gates behave exactly like the local ones; upgrading means editing that file **and** re-running
  `cargo fmt --all` in the same change.
- **Dioxus is not pinned.** `crates/exam-app/Cargo.toml` says `version = "0.7.9"` (a caret range) and the
  lockfile resolves **0.7.10**. README / R-004 claim `=0.7.9` pinning — that claim is stale.
- **The perf budget is machine-relative — and since 2026-11-25 it no longer relies on one magic number.**
  `build_index` (`perf_budget.rs`) now has **two** gates:
  - a **ratio gate** (machine-independent): the bench measures the production path *and* a
    `RETURNING` control variant in the same run and asserts `prod / control ≤ 0.85`
    (measured 0.66 / 0.68 on two different machines). This is what catches the known regression.
    The engine exposes `RowidStrategy::{Lookup, Returning}` + `rebuild_with()` for it.
  - an **absolute cap of 35 ms**, scaled by a **machine speed factor** measured in the same run
    (the control variant doubles as the speed gauge; clamped to `[0.5, 4.0]`).
  The anchors stay pinned (`BUILD_INDEX_FIXED_MS = 16.845`, `BUILD_INDEX_REGRESSION_MS = 24.622`
  — the latter is also the speed-factor baseline, so re-calibrating means re-measuring that **one**
  constant). `search_fts` is 2.5 ms and `search_like` 3.0 ms. `EXAM_PERF_BUDGET_SCALE` is clamped to
  `MAX_SCALE = 1.0` (the cap may only tighten, never loosen) — a shared runner no longer needs it.
  `scripts/perf_gate_red_test.sh` injects the regression and asserts the gate really goes red.
- **Two different data-root env vars, on purpose.** The GUI reads `EXAM_LOOKUP_DATA_ROOT`
  (`state.rs::ENV_DATA_ROOT`); the scripts and the `smoke_realdata` example read **`EXAM_DATA_ROOT`**. They are
  not interchangeable — setting one does nothing for the other.
- **`cargo test` compiles examples but never runs them**, so `smoke_realdata` (the only consumer of the real
  1768-question data root) sits outside test coverage. Run it explicitly. The `block v0.1.6` future-incompat
  notice on every cargo command is expected noise, not a regression.
- **Git layout is unusual.** `origin/HEAD` points at `audit-fix-2026-10-12`, not the branch you are on — a
  worktree created from `origin/HEAD` therefore lands on the audit-fix base. Check `git log --oneline` in the
  worktree before assuming you have the current tree.
- **Machine-level git limits**: the GitHub OAuth token lacks the `workflow` scope, so any push touching
  `.github/workflows` is rejected (put workflow commits last; the root fix needs
  `gh auth refresh -h github.com -s workflow`); and the network to github.com is flaky — use `git ls-remote` to
  confirm a push landed rather than trusting a truncated `git push` exit code.

## Where the docs live

- `README.md` — project overview, phase table, data contract for `banks/<name>.json`.
- `HANDOFF.md` — current state, phase log, key-file index. **Read this first** in a new session.
- `docs/architecture.md`, `docs/engine-design.md`, `docs/port-from-python.md` — design deep-dives.
- `docs/reports/R-0NN-<slug>.md` — one report per decided issue (search ranking deviations, caching, coverage,
  perf baselines); `R-COVERAGE.md` / `R-PERF.md` / `R-FINAL.md` are the roll-ups.
- `docs/plans/` — dated implementation plans; each file's `T<n>` entries are the tickets.
- `docs/agents/issue-tracker.md` — where tickets live, how IDs are numbered, and what "closed" means.
