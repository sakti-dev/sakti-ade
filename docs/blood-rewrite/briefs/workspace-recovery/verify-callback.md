# Verify workspace recovery

The Verify delegate timed out before changing the starter. The integration
owner took over the read-only discovery and blocked/stale receipts. These
callbacks preserve the old run and recheck the current review in the receipt
transaction. Native continuation remains open. The Verify pump needs the
frozen verification ledger, the native session position and the exact prompt
and model proof before it can reserve a successor.

Own `apps/host-blood/src/transport/workspace_recovery_verify.blood` and a focused adjacent test. Read AGENTS.md and [worker guidance](../README.md). Parent owns shared compilation, Iroh route composition, and E2E.

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/transport/workspace_recovery_verify.blood` | Keep the Rust-derived candidate predicate in `verify_workspace_recovery_candidates`. Implement the role-specific blocker evaluation and exact resume callback. |
| `apps/host/src/missions/verify/recovery.rs` | Reference candidate identity, decision precedence, current-authority checks, receipts and successor launch. |
| `apps/host-blood/src/transport/workspace_recovery_wire.blood` | Reuse `WorkspaceRecoveryRow`, `WorkspaceRecoveryTarget`, `WorkspaceRecoveryResult` and the result insert transaction helper. |
| `apps/host-blood/src/harnesses/providers/pi/witness.blood` | Local Pi identity comparison where applicable. That comparison alone is insufficient to launch a successor. |

Expose `list_verify_workspace_recovery(path: str) -> Vec<str>` of encoded public rows and `resume_verify_workspace_recovery(path: str, request_id: str, target: WorkspaceRecoveryTarget) -> WorkspaceRecoveryResult`. Both use `WorkspaceRecoveryError`. Preserve exact Rust target identity, decision precedence, and wire text. Recheck under an immediate writer transaction and return exact durable replay on a race. Port live continuation when the required durable authority and normal scheduler seam exist. Keep evidence gaps blocked and describe the missing boundary. Never infer that a provider stopped pre-offer from a generic error. Verify stale targets, concurrent replay and no successor launch on ambiguous effects. The starter is a direct SQL port, so the typed translator does not apply.

Public envelope example follows.

```json
{"method":"POST","path":"/v1/workspace/recovery/resume-all","body":{"request_id":"00000000-0000-4000-8000-000000000001","items":[{"scope":"verify","mission_id":"00000000-0000-4000-8000-000000000002","attempt_id":"00000000-0000-4000-8000-000000000003"}]}}
```
