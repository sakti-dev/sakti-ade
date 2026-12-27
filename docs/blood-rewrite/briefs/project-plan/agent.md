# Agent adapter

Implement one provider adapter behind
`host_blood.agents.Adapter`. Start with the existing managed Vibe ACP
behavior for this slice. Own
`apps/host-blood/src/harnesses/providers/vibe/acp.blood` and
`apps/host-blood/src/harnesses/providers/vibe/__test__/vibe_tests.blood`. Report any native
process integration required to the integration owner.

## Reference

- [Shared interfaces](../../INTERFACES.md)
- [Vibe implementation](../../../../apps/host/src/harnesses/providers/vibe/)
- [Provider model preferences](../../../architecture/protocol.md#provider-model-preferences)

## Deliverable and checks

1. Resolve the explicit selection or configured default against the
   supported runtime, model, profile, and options without spawning an
   agent. Start one fresh session for an accepted request and pass its
   frozen selection, prompt, and eligible history.
2. Translate provider output into pending, text delta, completed, or a
   typed failure. Reads have a bounded wait. Make close idempotent and
   ensure termination and reaping on normal completion, cancellation,
   and failure. Treat process-local run IDs as opaque.
3. Exercise the adapter against a local deterministic fake ACP process.
   Cover startup, delta ordering, provider error, malformed output, and
   repeated shutdown. Report which behaviors were verified with the
   fake and whether a credentialed provider run was performed. Avoid
   provider credentials in fixtures or logs.
