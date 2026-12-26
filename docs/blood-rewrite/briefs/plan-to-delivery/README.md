# Plan to multi-Project delivery

Start from two Projects registered over Iroh. A completed Plan turn scoped to
both Projects leads to an explicit Mission proposal and approval. A managed
Specify turn reads both checkouts, proposes a revision with three deliverables,
and waits for explicit approval. The existing multi-Project Build then runs
two parallel Workers, a dependent slice, Verify, and Merge to Done. The
acceptance test uses fake ACP, real Psychoscript and Git, and a migrated database
without seeding product state through SQL. Restart before Specify approval and
check request replay and stale revision refusal.

## Boundary and ownership

The coordinator owns Iroh dispatch, migration, and final verification.
Use existing Plan and Specify routes. Add
`POST /v1/mission-proposals`, `GET /v1/mission-proposals/{id}`, and
`POST /v1/mission-proposals/{id}/approve` with the bodies in
`missions/approval/contract.blood`. Fresh writes return 202, exact replay 200.
The proposal explicitly records a completed Plan turn and its selected Projects.
Treat prose emitted by the provider as evidence, not authorization.

| Lane | Brief |
| --- | --- |
| Plan proposal and Mission approval | [Approval](approval.md) |
| Specify worktree scope and Code Mode | [Mounts](mounts.md) |
| Specify check field and revision validation | [Validation and parity](validation.md) |
| Public separate-process acceptance | [Iroh E2E](e2e.md) |

Read [worker guidance](../README.md). The coordinator runs shared-checkout
builds and tests. Use isolated scratch for worker checks and the pinned Nix
shell. Rust build and test use Forge with at most two build and test jobs.
Keep the contract stable and coordinate interface gaps with the parent.

## Translation and differential checks

Base `28379e6e`. The unchanged protocol crate's typed report from the Build wave
is `.scratch/blood-rewrite/build/protocol/translation.json` with generated
source in the adjacent `port.blood`. `ba.py translate crates/protocol/Cargo.toml
<out> --rustc` generated 25 of 38 active bodies; the Specify deliverable validator
is a TODO. No generated implementation is needed here. Mission approval,
mounts and transport are private Host orchestration. Reuse the existing Blood
adapters and colocated tests as starters.

Use agnogad/blood-anything for a narrow differential check on graph validation.
The pinned verifier checkout is
`.scratch/blood-rewrite/plan-to-delivery/verifier` at
`2fd737005fa9920aa2968a03d0f099f7777d1275`. Compare Rust
`validate_deliverables` with Blood `validate_deliverables` for valid IDs and
titles, empty reference lists, and the same declared Project membership. Include
valid graphs, cycles and unknown dependencies. Keep reference validation,
canonical revision serialization, and storage outside this parity adapter.
The coordinator will run the comparison from the provided scratch harness.
