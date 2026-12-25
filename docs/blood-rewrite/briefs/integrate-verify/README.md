# Integrate one Work Slice and Verify

Consume a completed Worker patch from the durable Work Slice. Publish it to
a private Git Mission ref for the Build. Pin the new commit and the approved
Specify revision for read-only Verify. A passing verdict opens In Review.
The registered checkout and target branch stay outside the integration
operation. A conflict keeps the Worker worktree and records the blocker.

The integration owner owns the additive SQLite schema, durable dispatch,
Iroh registration, and the combined parity test. Move quickly in the Blood
inner loop. Follow [worker guidance](../README.md) and report translation
use, blockers, and commands at handoff. Only the integration owner runs
compilation or tests in this shared checkout. Forge and two-job limits apply.

## Translation

Source `06238e89`. The integration owner ran the local Forge adapter on
`crates/mission-diff/Cargo.toml` with `ba.py translate ... --rustc`. The
report is at `.scratch/blood-rewrite/integrate-verify/mission-diff/translation.json`.
It generated 2 of 40 bodies, a range argument helper and error formatting.
The range helper failed `blood check` because the generated push borrows
a value the vector needs to own. The Git collection and execution
functions are TODOs. Reuse the existing
Blood Git process helpers and the durable Worker diff shape. Runtime
comparisons were not run. Integration, Verify runtime, SQLite, and Iroh
are wired into the Rust Host binary and have no small standalone crate
root for their orchestration.

## Acceptance

The separate Iroh client reads the persisted Worker result, waits for Verify
to reach In Review, and checks the Mission commit and approved revision.
After restart the same commit and verdict are visible and no second Worker
or reviewer runs. The fixture uses fake ACP and a real Worker worktree.
