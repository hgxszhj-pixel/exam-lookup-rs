# Domain Docs

How the engineering skills should consume this repo's domain documentation when exploring
the codebase.

## Layout: single-context

One bounded context. Rust workspace, one product, one data lineage (Python `exam-lookup`
→ `banks/` + `crawl/` → SQLite index → Dioxus GUI). No `GLOSSARY-MAP.md`.

```
/
├── docs/
│   ├── agents/            ← this file + issue-tracker.md + triage-labels.md
│   ├── reports/R-0NN.md   ← decision & limitation records (this repo's ADR layer)
│   ├── plans/             ← multi-step plans
│   ├── architecture.md    ← data flow, module boundaries, invariants
│   ├── engine-design.md   ← design decisions and their rationale
│   └── port-from-python.md← Python → Rust module mapping, incl. deliberate non-porting
└── crates/
```

## Before exploring, read these

- **`docs/architecture.md`** — the authoritative module-boundary table and the four invariants.
  Read this first when touching anything in `crates/exam-engine/`.
- **`docs/engine-design.md`** — *why* each major choice was made (inventory vs linkme, FTS5 vs
  Tantivy, thiserror vs anyhow). The "设计取舍" section is the rationale trail.
- **`docs/reports/R-0NN.md`** — the decision/limitation records. Each is one non-negotiable or
  known-deviation record. Read the ones whose subject you're touching; the code comments cite
  them by id (e.g. `R-001` for the CJK trigram degradation, `R-009` for the bm25 ordering
  deviation, `R-PERF` for the performance budgets).
- **`CLAUDE.md`** — the ten key invariants and the gotchas that are not derivable from reading
  the code in one sitting.

If any of these files don't exist, **proceed silently**. Don't flag their absence.

### `GLOSSARY.md` and `docs/adr/` do not exist yet

The `/domain-modeling` skill (reached via `/grill-with-docs` and
`/improve-codebase-architecture`) creates them lazily, when terms or decisions actually get
resolved. It should **not** duplicate what `docs/reports/R-0NN.md` already records:

- A new **term** (a concept that shows up in stems, options, or reports and needs one stable
  Chinese word for it) → `GLOSSARY.md`.
- A new **decision with rationale** → an `R-0NN` report, following the existing format
  (`docs/reports/R-001.md` is a good size reference).

## Use the repo's vocabulary

This repo's domain vocabulary is **Chinese** and lives in the source data and the docs:

- Domain nouns come from the question banks (`高空作业`, `保密`, `问答材料`) and the
  `crawl/` cards — they are exam content, not code identifiers.
- Code identifiers are **English** (`IndexBuilder`, `SearchQuery`, `DataRootWatcher`).
  Never rename one to match the other.
- Architectural nouns are English (`module`, `interface`, `seam`, `adapter`) — the codebase
  comments use them consistently.

When your output names a domain concept (in an issue title, a refactor proposal, a hypothesis,
a test name), use the term as it appears in the repo. Do not invent a synonym the repo avoids —
e.g. say `data_root`, not "the bank folder"; say `banks/` and `crawl/`, not "the JSON files".

## Flag conflicts with existing records

If your proposal contradicts an existing `docs/reports/R-0NN.md`, surface it explicitly rather
than silently overriding:

> _Contradicts R-001 (CJK trigram degradation) — the LIKE fallback is the sanctioned behaviour,
> worth reopening because…_

The same applies to `docs/architecture.md`'s 不变量 section (four numbered invariants) and to
the acceptance gate quoted in `HANDOFF.md`:

```
cargo build --workspace
cargo test  --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

Any change that touches `crates/exam-engine/src/parse.rs` (`norm` / `stem_of`) or the CJK search
path must stay byte-compatible with the Python `exam-lookup` implementation — `scripts/dump_parity.sh`
is the parity gate for that, not a nice-to-have.
