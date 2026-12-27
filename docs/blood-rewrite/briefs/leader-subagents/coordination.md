# Leader coordination and Worker replies

Own `apps/host-blood/src/missions/specify/leader_tools.blood` and new files
under `apps/host-blood/src/workers/` for the Worker-side mutations.
Keep `parse_leader_message` and confirm the Rust message limits against
`apps/host/src/missions/specify/bindings.rs` and the worker chat dispatcher.
Port `orchestration.status`, `worker.message`, `work_slice.manage` and the
live Worker completion, message and checklist tools in
`apps/host/src/workers/codemode.rs`. Trace the normal Rust policy before
exposing any older aliases.

Use Blood Build, slice and generation identity on every operation. Reuse
the canonical scheduling and Worker recovery commands for effects that
already exist. Resolve current attempts in the same transaction as the
durable mutation, and do not send again on an exact replay. Keep the
Worker report, pinned workspace checkpoint and acceptance checks tied
to the current attempt. Report a precise remaining gap if an underlying
checkout or checkpoint API is missing. Leave parent catalog and runtime
files to integration. Include focused fixture cases for stale and
foreign attempts, replay, unresolved checklist and an accepted report.
Follow AGENTS.md and leave shared builds and E2E to the parent.
