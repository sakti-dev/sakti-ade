# Subagent dispatch

Own `apps/host-blood/src/toolkits/subagents/dispatch.blood` and adjacent
dispatch tests. Keep `parse_preset` and port the production `subagent.run`
arguments and parent-grant checks from
`apps/host/src/toolkits/subagents.rs` and
`apps/host/src/toolkits/codemode/supervisor.rs`.

Use existing Blood Agent Adapter and role-scoped tool calls. Implement
General and Explore as separate preset grants, with project/commit pins
for Explore and the expected empty workspace grant for General.
Preserve foreground/background and parent cancellation semantics.
Do not copy SQL from the journal lane. Coordinate the persistence
interface in the shared brief and make any unsupported provider,
session, or mount behavior explicit. Parent owns Host call-site wiring
and E2E. Follow AGENTS.md and leave shared builds and E2E to the parent.
