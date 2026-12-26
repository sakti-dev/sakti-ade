# Host inspection APIs

Base `cf65c365`. Read [AGENTS.md](../../../../AGENTS.md) and
[worker guidance](../README.md). Use the pinned Nix shell and Forge for
Rust. Run at most two build/test jobs. The parent runs builds and
tests in the shared checkout. Coordinate before any focused run.
Use disposable data and fake providers. Leave changes in the shared
checkout. Report the focused test to run, translation reuse and any
remaining gap. Short iterations with focused checks are preferred.

| Lane | Brief |
| --- | --- |
| Mission and proposal inventory | [mission-inventory.md](mission-inventory.md) |
| Worker attempt details and blockers | [worker-attempts.md](worker-attempts.md) |
| Worker integration receipts | [worker-integrations.md](worker-integrations.md) |
| Worker runtime capabilities and model discovery | [worker-capabilities.md](worker-capabilities.md) |

Each lane owns its domain projection and one route function in
`apps/host-blood/src/transport/`. The starter signatures use the
existing `IrohRoute` and `iroh_reply`. A handler returns `.None` for
paths owned elsewhere, and a complete status/body envelope for an
owned path. Use the existing Iroh path query convention. The parent
owns `iroh.blood`, schema coordination and the integrated acceptance
test. Add no shared migrations for a read projection. A missing
optional table in an older database can mean an empty projection or
fallback to another persisted layout. A query failure in a present
layout must surface as a storage error.

Acceptance runs the public routes against empty, Rust-written and
Blood-written state as applicable, then checks restart, a known
missing resource and invalid input. Preserve existing write routes.
