# Multi-Project delivery

The [shared Blood contract](../../../../apps/host-blood/src/missions/delivery/contract.blood)
is frozen for dispatch. Report any interface gap to the integration owner.
This wave uses an additive multi-Project path over the same migrated database.
Already-saved single-Project Builds and their Iroh behavior remain readable.

## Acceptance

A Mission has API and desktop Projects. API and desktop slices run concurrently.
An acceptance slice depends on both and waits for both integration receipts.
Each Project accumulates changes on its own managed Mission ref. Verify runs all
approved checks against the combined candidates and returns one review over both
Projects. One approval starts Merge in saved Project order. The second Project
blocks after the first has landed. A restart and a fresh approval of the still-valid
review resume the second Project from the saved receipt. Done requires both.

## Ownership

| Lane | Files |
| --- | --- |
| [Build and scheduler](scheduler.md) | `apps/host-blood/src/missions/work_slices/multi_*.blood` and colocated tests |
| [Git integration](integration.md) | `apps/host-blood/src/missions/integration/multi_*.blood` and colocated tests |
| [Combined Verify](verify.md) | `apps/host-blood/src/missions/verify/multi_*.blood` and colocated tests |
| [Merge and recovery](merge.md) | `apps/host-blood/src/missions/merge/multi_*.blood` and colocated tests |

The integration owner supplies additive Reylo migration, review persistence,
coordination and Iroh projections, bounded Worker dispatch, and the changes that
let the existing Worker run from a Project's current integrated tip. Keep the
existing one-slice stack usable. Use fresh disposable Git repos and SQLite files
for tests. The integration owner runs shared-checkout builds and tests. Each
worker may iterate in an isolated scratch package. All Rust verification uses
Forge from the pinned Nix shell, at most two build and test jobs. Read the
[shared worker guidance](../README.md) before starting.

## Shared coordination and storage

- Work identity is `(build_id, slice_id, attempt_id)`. The coordinator starts
  only a successfully persisted claim, with at most two concurrent Workers in
  the first runtime. Allow at most one active or unintegrated slice per Project.
  Worker completion and integration are separate transitions.
- The scheduler and merger lanes each own a SQL schema constant for their lane.
  The integration owner will turn those into Reylo migrations. Each lane can
  seed tests by executing its constant. Use disjoint new tables prefixed
  `blood_multi_`; reuse existing Project, Specify, approval gate and activity
  stores where compatible. Record table names and exact projection keys at handoff.
- Persist the approved graph, the declared Project order, each pinned base and
  mutable Mission tip. Immutable integration receipts fence expected tip,
  slice and attempt. Claim reads the current integrated Project tip, verifies
  every prerequisite is integrated and applies the reservation atomically.
- Verify reads the entire ready graph. The parent saves the resulting JSON
  `Review` and follows the entire pin set. The parent owns the integration seam
  for checking the current review before Merger.approve. Merger owns matching it
  to the graph and fencing operation/Project progress, including exact IDs.
- An applied Project receipt survives later failures and approval renewal.
  A stale pin fails closed and requires fresh Verify. An ordinary obstruction
  such as a dirty checkout can be retried with a new request under the same
  passing review after all remaining pins are rechecked. Exact request replay
  returns the original acceptance even when stale. Done requires all receipts.

## Translation record

Base revision `a9663994`. The scheduler crate has the same implementation
as the earlier Build wave. Its existing typed artifact is
`.scratch/blood-rewrite/build/scheduler/{port.blood,translation.json}`
from `ba.py translate crates/scheduler/Cargo.toml <out> --rustc`. It
generated 0 of 4 active bodies. The partial package passed Blood type-check,
with no runtime comparisons. The graph gate is hand-written at its target
path. Git integration, Verify, and Merge orchestration live in private Rust
Host modules. Existing Blood adapters are the starters for those lanes.
The earlier mission-diff report generated 2 of 40 bodies and failed check
on a borrowed string push. Neither generated body implements this wave.
