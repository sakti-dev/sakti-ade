# Ordered multi-Project Merge and recovery

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/missions/delivery/contract.blood` | Implement `Merger.Sqlite(path)` and use `Review` as the approval input. |
| `apps/host-blood/src/missions/merge/{git,store}.blood` | Reuse the per-Project lock, Git witness, CAS and durable replay patterns. |
| `apps/host/src/missions/merge/{recovery,store,git}.rs` | Reference all-pin preflight, partial receipt recovery, and order. |

Own `merge/multi_*.blood` and `merge/__test__/multi_*_tests.blood`.
Persist the approved ordered pin set before Git effects. Refuse stale pins
before the first effect and recheck remaining pins before each Project.
Validate existing receipts and skip those Projects. Use the existing
per-Project Git witness keyed by operation and Project ID. Persist progress
after each Project before proceeding. A crash after Git but before SQL
reconciles the witness and saves the same receipt. On blocked or stale
result retain prior successes. Resume with a fresh request after an ordinary
obstruction clears. For a moved pin require a fresh Review, honoring prior
success receipts. Check exact replay by request, Mission and review ID before
admitting against current state. Done requires every Project.
First test: a fake Git service lands Project 1, blocks Project 2, and
after reopening the store a fresh approval touches only Project 2.
