# Subagent recovery receipts and replay

Follow [the Blood worker guide](../README.md) and `AGENTS.md`. Own
`apps/host-blood/src/toolkits/subagents/witness_recovery.blood` and its
existing tests. The parent owns live provider wiring and E2E.

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/toolkits/subagents/witness_recovery.blood` | Keep the existing candidate helpers, effect barrier and lineage CAS. Use the new `witness_request_member` inside the writer transaction. |
| `apps/host/src/toolkits/subagents/recovery.rs` | Follow membership, durable result lookup, authority comparison, and result insertion within the replacement transaction. |
| `apps/host/reylo/schema.sql` | Reuse `workspace_recovery_results`, including its primary key. |

Expose an entry point that accepts `WitnessRecoveryRequest`. Give the
caller the public outcome and reason plus a launch descriptor only when
this invocation actually committed a replacement. A replay must not
return a second launch descriptor. A false or missing provider proof
blocks replacement. Consult and preserve the old attempt ID in the
receipt. Proof inspection stays outside the SQLite transaction. Recheck
the observation, membership, absence of effects, and authorization
inside the writer transaction. Test blocked, stale and successful
receipts, replay, and two requests racing for the same old attempt.
Keep the existing non-wire tests working without a route binding.

The starter ports SQL and typed storage boundaries by hand. Translator
output is unsuitable for this SQLite transaction and live authority seam.
Report starter reuse, focused checks and open integration requirements.
