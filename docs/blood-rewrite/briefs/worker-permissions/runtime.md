# Broker Worker tools and preserve capability checks

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/workers/run.blood` | Keep WorkerTools as the concrete workspace adapter downstream of the new guard. |
| `apps/host-blood/src/workers/permission_contract.blood` | Scope and action identity. |
| `apps/host-blood/src/toolkits/codemode/process.blood` | Helper imposes a short wall-clock deadline. |
| `apps/host-blood/src/harnesses/providers/vibe/acp.blood` | Current adapter cannot prove workspace confinement. |
| `apps/host/src/workers/execution/{dispatch,capabilities}.rs` | Runtime capability matching and blocked fallback. |

Own `apps/host-blood/src/workers/permission_dispatch.blood` and colocated
tests. Keep production Vibe restricted modes blocked. Build an injectable
tool guard that classifies each allowed tool using worker_tool_policy and
proves decisions against a Host-issued PermissionRun, never provider
arguments. For a guarded write, validate and bind exact arguments and
return a structured pending result with permission_id while approval
is pending. Do not hold the Psychoscript helper open waiting on humans.
A later exact call with a Host-selected permission ID may proceed only
when consume_permission grants it. Never trust an ID supplied by JS.
Separate proof from effect and recheck the existing Worker workspace
scope immediately before calling Files. Reject stale generation,
denied/unavailable, unsupported, and mismatched actions without invoking
the downstream tool. Do not call a real provider under restricted mode for
this lane. Start with a fake downstream that counts writes and a fake
decision provider. Coordinate SQLite wire-up with the store lane; keep
unfinished integration references in scratch.
