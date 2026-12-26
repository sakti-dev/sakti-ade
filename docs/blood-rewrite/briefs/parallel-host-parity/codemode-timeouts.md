# Code Mode script deadlines

Read `AGENTS.md` and shared briefs guidance. Parent owns Iroh and integration.

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/toolkits/codemode/deadlines.blood` | Start from `script_timeout_ms`; preserve the final cap by the enclosing turn. |
| `apps/host/src/toolkits/codemode/{roles,supervisor}.rs` | Match the role capabilities and supervisor's optional `timeout_ms` clamp. |
| `apps/host-blood/src/agents/codemode_bridge.blood` | Add optional timeout to the strict ACP script schema, parser and execution. |
| `apps/host-blood/src/workers/run.blood` | Preserve cancellation and the remaining Worker turn budget. |

Apply role defaults and maxima across wired callers. The provider may request
a duration but may not change tool grants or extend the enclosing turn. Preserve
deduplication for a repeated ACP request, including changed timeout in identity
checks where the existing bridge compares arguments. Cover absent, too-small,
oversized, invalid and near-deadline timeout values. Keep the explicit minimum
for requested Bash commands. This small draft directly adapts the Rust clamp.
Coordinate shared tests with the parent.
