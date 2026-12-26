# Host handoff and recovery parity

Base `d57067c2`. Read [AGENTS.md](../../../../AGENTS.md) and
[worker guidance](../README.md). Use disposable data and fake ACP.
Use Forge in the pinned Nix shell for Rust. Direct Cargo check/build/test
is prohibited. One agent runs compilation or tests at a time. Use at most
two build and test jobs. Coordinate with the parent before running tests.
The parent owns merge of shared changes, migration and public E2E.
Keep Client out of scope. Report focused test commands, integration needs,
translation reuse and remaining gaps. Leave edits in the shared checkout.

| Lane | Brief |
| --- | --- |
| Active Build handoff | [handoff.md](handoff.md) |
| Restricted structured edits | [restricted-edits.md](restricted-edits.md) |
| Pinned supporting files | [skill-files.md](skill-files.md) |
| HTTPS relay and cross-machine harness | [https-relay.md](https-relay.md) |

The public seams are the existing Mission Resume All route, existing
Worker Code Mode calls and approval route, worker `read_skill` by ID,
role `read_skill` by name, and the Iroh request/subscription ALPNs.
Changes must preserve replay behavior and supported persisted layouts.
