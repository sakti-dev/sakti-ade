# Workspace recovery request journal

Baseline `aad4c269`. Follow [the Blood worker guide](../README.md) and
`AGENTS.md`. Own `apps/host-blood/src/transport/workspace_recovery_wire.blood`
and its adjacent tests. The parent owns the live route registration,
role bindings and headless E2E.

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/transport/workspace_recovery_wire.blood` | Keep the in-place target and result types and canonicalizer. Add strict decoding and the durable shared request/receipt functions here. |
| `apps/host/src/projects/onboarding/recovery.rs` | Use `valid_id`, `valid_row`, and `list` through `stored` for parity. Leave the role-specific Onboarding seal to its own lane. |
| `apps/host/reylo/schema.sql` | Reuse `workspace_recovery_requests` and `workspace_recovery_results`. |
| `apps/host-blood/src/toolkits/subagents/witness_recovery.blood` | Example of typed SQLite transaction and error mapping. Do not edit it. |

Preserve canonical, lowercase UUID v4 validation, the 32 KiB submission
limit, rejection of unknown keys and scopes, ascending mission order,
and one target per mission. The SQL request claim and comparison must be
atomic. An identical retry gets the durable results and skips callbacks
already settled. A different target set under the same request ID gets
409. A role result must match the stored receipt before the request can
resolve. Keep the role's state mutation and result insert under the
role's own writer transaction. Use a fake service to exercise the shared
contract, including partial completion and resumed request processing.

Use these public request envelopes for the focused wire checks:

```json
{"method":"GET","path":"/v1/workspace/recovery"}
{"method":"POST","path":"/v1/workspace/recovery/resume-all","body":{"request_id":"00000000-0000-4000-8000-000000000001","items":[{"scope":"subagent","mission_id":"00000000-0000-4000-8000-000000000002","attempt_id":"00000000-0000-4000-8000-000000000003"}]}}
```

The parent will bind the routes after role support is available. This
lane's UUID predicate reuses the existing Blood validator, then rejects
uppercase. The remainder is serde, async orchestration, and SQLite
transactions, so no new `ba.py --rustc` draft is needed here.
Report the starter code you reused, focused verification and any gaps.
