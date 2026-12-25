# First Merge and Done

One approved, passing Verify review pins the Project, target branch and tip,
and exact Mission commit. This slice fast-forwards only from the verified
target tip to the reviewed Mission commit. Target or Mission pin movement
invalidates the approval and returns a Verify blocker. A diverged target
requires a new combined candidate review, a follow-on to this fast-forward
slice. Dirty or foreign worktrees block Merge before Git effects.

The Iroh request uses the Rust shape `{request_id, review_id}`. The Host
persists the approval before its background Git runner starts. The expected
old values and Git witness are bound to the persisted request. Recovery
observes the witness before acknowledging a result. Exact replay returns the
receipt identity, and a changed payload using the same request ID conflicts.

The integration owner owns Verify pinning, SQLite migration and receipts,
Iroh wiring, and combined verification. The Git and E2E lanes have disjoint
files in the shared checkout. The integration owner is the sole runner of
compilation and tests. Follow [worker guidance](../README.md) and report
translation use, iteration blockers, and checks at handoff.

## Translation

Reference revision `65227b96`. The merge job, Git checkout transaction, and
receipts are private modules in the Rust Host binary. Inspect
`apps/host/src/missions/merge/{git,http,store,recovery}.rs`. There is no
standalone library root for these implementations. The prior typed protocol
translation at `.scratch/blood-rewrite/build/protocol/translation.json`
does not include `apps/host/src/missions/contract/mod.rs::MergeRequest`,
which is a two-field wire struct. Git and E2E work use the existing Blood
process, checkout, and fixture patterns.

## Verification handoff

The Git port follows the guarded command pattern from the Blood integration
adapter. The parity lane reuses the existing Build and Verify fixture and
uses SQLite backups for isolated Merge scenarios. The recovery scenario
restores a queued database receipt against an already-applied Git witness
to exercise the interruption boundary deterministically.
