# Mission Lifecycle Parity

Base `79a4c01c`. Read AGENTS.md and [shared guidance](../README.md).
This is Host work. The coordinator owns transport routes, shared schema
migration, integrated verification, and all Iroh E2E. Workers use focused
tests, with one compile/test owner per checkout and at most two Rust build
and test jobs through Forge. Use isolated scratch for overlapping checks.

| Lane | Brief |
| --- | --- |
| Lifecycle projection and Resume All | [Lifecycle](lifecycle.md) |
| One scheduler for new delivery Builds | [Delivery](delivery.md) |
| Specify controls and Build-bound recovery | [Specify](specify.md) |
| Work Slice adjustment | [Adjustment](adjustment.md) |

The shared types are in `apps/host-blood/src/missions/lifecycle/contract.blood`.
Lane functions return delivery.Error or specify.StoreError as stated below.
The coordinator will register the routes after their functions bind.
Keep existing Rust/Blood compatibility routes and data available. Use
durable idempotency, transact mutations with their receipts, and retain
historical attempts and completed integration/merge evidence.

The shared-repo E2E will use a packaged Host, fake ACP and disposable Git
repos. Exercise one- and two-Project delivery, Specify cancel/save and
stale approval, restart mid-Build, Resume All, slice adjustment, and Done.
Keep baseline Recovery and Restricted Worker scenarios as regression
checks. Use no real provider accounts.

## Typed translation

Generation emitted two bodies with zero blocked functions and zero diagnostics.

The Forge-backed command ran
`ba.py translate .scratch/blood-rewrite/mission-lifecycle/rules.rs .scratch/blood-rewrite/mission-lifecycle/typed --rustc`.
The input projects phase recognition from Rust
`apps/host/src/missions/lifecycle/mod.rs::snapshot` and the external
dependency guard from `apps/host/src/missions/work_slices/adjustment.rs::validate_extra_graph`.
See `typed/{port.blood,translation.json}` under that scratch root.
The phase starter maps Rust labels to typed Blood Phase values and the
dependency helper retains the generated Boolean semantics. Runtime
comparison is separate. Stateful Rust scheduling, Specify SQL, and wire
adapters have no useful standalone typed translation root in this wave.
