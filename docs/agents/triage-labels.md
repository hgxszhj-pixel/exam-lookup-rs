# Triage Labels

The skills speak in terms of five canonical triage roles. This file maps those roles to the
actual label strings used in this repo's issue tracker.

| Label in mattpocock/skills | Label in our tracker | Meaning                                  |
| -------------------------- | -------------------- | ---------------------------------------- |
| `needs-triage`             | `needs-triage`       | Maintainer needs to evaluate this issue  |
| `needs-info`               | `needs-info`         | Waiting on reporter for more information |
| `ready-for-agent`          | `ready-for-agent`    | Fully specified, ready for an AFK agent  |
| `ready-for-human`          | `ready-for-human`    | Requires human implementation            |
| `wontfix`                  | `wontfix`            | Will not be actioned                     |

When a skill mentions a role (e.g. "apply the AFK-ready triage label"), use the corresponding
label string from this table.

Edit the "Label in our tracker" column to match whatever vocabulary you actually use.

## How the role is recorded here

The tracker is local markdown (`.scratch/`), so there are no GitHub labels to create. Each role
is written as a `Status:` line near the top of the ticket file:

```markdown
Status: needs-triage
```

The same five strings are used verbatim, so a ticket's status line and the table above never drift.
`ready-for-agent` is the gate for handing a ticket to an autonomous agent — it means the spec is
complete enough that no clarification question is expected.
