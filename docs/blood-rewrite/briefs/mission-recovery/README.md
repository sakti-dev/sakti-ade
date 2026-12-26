# Mission Recovery & Control

| Lane | Brief |
| --- | --- |
| Durable Worker commands and scheduler fencing | [Lifecycle](lifecycle.md) |
| Mission permission mode and dispatch guard | [Permissions](permissions.md) |
| Repair rounds after Verify or Merge | [Repair](repair.md) |
| Public Iroh regression | [End to end](e2e.md) |

Shared types live in
`apps/host-blood/src/missions/delivery/recovery_contract.blood`.
Use the shared worker guidance in [README.md](../README.md). The coordinator
owns Iroh wiring and runs compilation and tests in the shared checkout.
Keep all SQLite migrations additive. Base f9674794.

The Rust transition guards are inline in
`apps/host/src/workers/execution/http.rs` under `Action::Control` and
depend on SQLite and live process state. The coordinator projected only
the pure Resume and Retry admission predicates into
`.scratch/blood-rewrite/mission-recovery/eligibility.rs` for
`ba.py translate --rustc`. The typed report and generated code are in
`.scratch/blood-rewrite/mission-recovery/typed/`. The first run with
`--verify` reported that these boolean-only functions have no numeric
verification ABI. State transactions and permissions rely on focused
Typed generation emitted 2 of 2 bodies with no diagnostics. The common
Blood package check passed with the generated starter in its target module.
tests against the real Blood implementation. Compare the pure predicates
with a truth-table oracle in the pinned differential verifier if practical.

## Eligibility parity

The Rust oracle imports the projected predicates. The Blood adapter imports
a copy of the target `recovery_rules.blood`. Each takes a JSON integer
from 0 to 31 with the intent bit at position 4. The flags model the two
pure decisions only. They do not exercise legal combinations of durable
states, active-run cleanup, generation checks or storage.

The pinned verifier from the previous wave passed 16 recorded cases and
16 held-out cases covering every input flag combination, rejected all
16 altered outputs and all 16 altered exit codes, and passed the gate.
The report is
`.scratch/blood-rewrite/mission-recovery/blood/eligibility/REPORT.md`.
The adapter and cases are alongside it and under the wave scratch root.
The verifier binary is
`.scratch/blood-rewrite/plan-to-delivery/blood-anything` at
`2fd737005fa9920aa2968a03d0f099f7777d1275`.
