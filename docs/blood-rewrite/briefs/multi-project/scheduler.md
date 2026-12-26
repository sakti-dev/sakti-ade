# Build approval and graph scheduling

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/missions/delivery/contract.blood` | Implement `Scheduler.Sqlite(path)`. Reuse `prerequisites_integrated` for the first DAG test. |
| `apps/host-blood/src/missions/build/sqlite.blood`, `src/missions/work_slices/slices.blood` under the Blood app | Reuse the admission, ledger, and activity transaction patterns. |
| `apps/host/src/missions/work_slices/{graph,claims,store}.rs`, `crates/scheduler/src/lib.rs` | Reference graph, readiness and ownership behavior. |
| `.scratch/blood-rewrite/build/scheduler/translation.json` | No usable body. Callback and collection blockers. |

Own `work_slices/multi_*.blood` and `work_slices/__test__/multi_*_tests.blood`.
Admit the full approved revision via `build_admissions`-style replay keyed
by request ID. Persist declared Project order and registered branch/base pins.
New Build IDs still need to work with the Mission gate and journal. Validate a
nonempty acyclic graph and exact Project membership. Persist claim, Worker result,
and integration receipt atomically with their own state transitions. An
awaiting-integration slice blocks a second claim for that same Project.
Restart fences running attempts as interrupted and keeps queued and completed
work. Distinguish worker failure from integration blockage and keep the diff
for inspection. State changes use the exact build, slice and attempt identity.
Return a slice-scoped existing Worker claim with the selected deliverable and
the current integrated Project tip. Do not edit the existing Worker.
First test: claim both independent slices, finish both Worker turns, and show
the acceptance slice becomes ready only after both integration receipts.
