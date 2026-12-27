# Subagent workspace recovery

Implement the Subagent workspace recovery callback and focused tests. Read
AGENTS.md and the [request journal contract](request-journal.md).

| Artifact | Work |
| --- | --- |
| `apps/host-blood/src/transport/workspace_recovery_subagent.blood` | Preserve the discovery population, including ambiguous delivery states, and bind the Subagent callback. |
| `apps/host/src/toolkits/subagents/recovery.rs` | Compare the parent stamp, stale check, active delivery authority, reason precedence, and exact resume behavior. |
| `apps/host-blood/src/toolkits/subagents/witness_recovery.blood` | Reuse the atomic witness replacement and exact request receipt where applicable. It returns a launch descriptor only to the writer that committed the successor. |
| `apps/host-blood/src/harnesses/providers/pi/witness.blood` | Use existing local role-specific Pi proof validation where applicable. |
| `apps/host-blood/src/transport/workspace_recovery_wire.blood` | Public row/target/result types and journal. |

Expose `list_subagent_workspace_recovery` and `resume_subagent_workspace_recovery`.
Match the Rust current-parent filter before emitting a row. Check recorded
effects before consulting live parent ownership. An absent live parent has
its own blocker. Do not commit a successful receipt if there is no way to
deliver its successor through the original parent. Verify stale parent,
ambiguous effects, missing live delivery, and exact replay.

The starter is direct SQLite observation. Typed Rust translation does not
cover the Host's durable and live ownership checks.
