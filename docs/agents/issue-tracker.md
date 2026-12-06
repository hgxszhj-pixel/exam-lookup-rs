# Issue tracker: Local Markdown

Issues and specs for this repo live as markdown files in `.scratch/`.

## Why local markdown

The `gh` CLI is **not authenticated** on this machine, so the GitHub issue path
(`gh issue create` / labels / native issue dependencies) is not usable today.
`.scratch/` is the zero-dependency alternative: it works offline, diffs in git,
and needs no third-party service.

`.scratch/` is **not** in `.gitignore` — tickets are meant to be committed
alongside the code they track.

## Conventions

- One feature per directory: `.scratch/<feature-slug>/`
- The spec is `.scratch/<feature-slug>/spec.md`
- Implementation issues are one file per ticket at `.scratch/<feature-slug>/issues/<NN>-<slug>.md`,
  numbered from `01`, never a single combined tickets file
- Triage state is recorded as a `Status:` line near the top of each issue file
  (see `triage-labels.md` for the role strings)
- Comments and conversation history append to the bottom of the file under a `## Comments` heading

## When a skill says "publish to the issue tracker"

Create a new file under `.scratch/<feature-slug>/` (creating the directory if needed).

## When a skill says "fetch the relevant ticket"

Read the file at the referenced path. The user will normally pass the path or the issue number directly.

## Wayfinding operations

Used by `/wayfinder`. The **map** is a file with one **child** file per ticket.

- **Map**: `.scratch/<effort>/map.md` (the Notes / Decisions-so-far / Fog body).
- **Child ticket**: `.scratch/<effort>/issues/NN-<slug>.md`, numbered from `01`, with the question
  in the body. A `Type:` line records the ticket type (`research`/`prototype`/`grilling`/`task`);
  a `Status:` line records `claimed`/`resolved`.
- **Blocking**: a `Blocked by: NN, NN` line near the top. A ticket is unblocked when every file
  it lists is `resolved`.
- **Frontier**: scan `.scratch/<effort>/issues/` for files that are open, unblocked, and unclaimed;
  first by number wins.
- **Claim**: set `Status: claimed` and save before any work.
- **Resolve**: append the answer under an `## Answer` heading, set `Status: resolved`, then append
  a context pointer (gist + link) to the map's Decisions-so-far in `map.md`.

## Relationship to this repo's existing doc workflow

This repo already keeps durable engineering records outside `.scratch/`. They are **not** the
issue tracker, and `.scratch/` does not replace them:

| Artifact | Role | Lifetime |
|---|---|---|
| `.scratch/<feature>/` | Working tickets for the current effort | Ephemeral — close out and delete when merged |
| `docs/plans/<date>-<name>.md` | Multi-step plan with Verify → Fix → Regression steps | Kept |
| `docs/reports/R-0NN.md` | A decision or known limitation that must not be silently forgotten | Kept permanently |
| `HANDOFF.md` | Session handover: current state, landed phases, pitfalls | Kept, rewritten each session |

Rule of thumb: a ticket is *work to do*; an `R-0NN` report is *knowledge that survives the work*.
When a ticket resolves a limitation, promote it to an `R-0NN` report in the same change.
