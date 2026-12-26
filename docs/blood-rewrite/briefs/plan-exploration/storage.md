# Exploration persistence and lookup

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/plan/exploration_contract.blood` | Public Exploration record. |
| `apps/host-blood/src/plan/exploration_sqlite.blood` | Starter probes the two existing tables. Add read and pin functions here. |
| `apps/host-blood/src/plan/{store,sqlite}.blood` | Plan Turn has an optional exploration_id. Same-transaction acceptance, append, finish, and startup recovery. |
| `apps/host/reylo/schema.sql` and `apps/host/src/plan/store.rs` | Reuse explorations and exploration_projects, including terminal CHECKs and adopted records. |

Own `plan/exploration_sqlite.blood`, `plan/sqlite.blood`, and
`plan/__test__/exploration_sqlite_tests.blood`. Add
`read_exploration(path, exploration_id) -> Option<Exploration>` and
`pin_exploration_project(path, request_id, project_id, commit) -> ()`,
both with Fs/Clock as needed and StoreError. The parent owns route UUID
validation and passes canonical IDs. Pin only the accepted scope of a
live turn, allow same-commit replay, reject changes, and mirror the pin
in plan_turn_projects and exploration_projects in the same transaction.
Prefer one transaction for reads of both record and scope.

Create the link with the scoped turn and journal, never for an unscoped
turn. Ensure acceptance replay returns the same Exploration ID and does
not mint new work. Mirror partial text and terminal state inside Plan's
existing transactions. Startup interruption must update the Exploration
and preserve committed findings. For adopted Rust rows, expose any
existing link and canonical scope. Keep existing focused fixtures usable
by installing both tables in new fixtures or using a schema presence
guard for older minimal fixtures. No new tables needed in this lane.
For indexed failure preserve the public Plan error code with the
existing plan_index_failures sidecar while satisfying terminal CHECKs.
First check acceptance/replay plus readback after a pin. Then verify
partial text/restart and terminal immutability.

No executable typed Rust body was useful for the transactions. Start
from the schema probe and existing Plan append/finish transaction.

Handoff: report focused checks and results, which generated behavior you
kept, what took the most iteration, and what example would have helped.
If there was no translated body, report the first runnable check that
unblocked the lane.
