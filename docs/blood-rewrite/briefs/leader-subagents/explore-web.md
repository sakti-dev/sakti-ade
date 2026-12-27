# Explore web fetch

Baseline `bda405ea`. Follow AGENTS.md and [the worker guide](../README.md).
Own `apps/host-blood/src/transport/role_web_fetch_runtime.blood` and its tests.
Use its in-place `explore_web_owner` starter to bind overflow to the
child, attempt, and script. Compare the Explore role in
`apps/host/src/toolkits/codemode/roles.rs` and reuse the existing bounded
web fetch, native web reader, and artifact store. See
`transport/worker_web_fetch.blood`, `toolkits/workspace/web_fetch.blood`
and `toolkits/codemode/artifact_publish.blood`.

Provide a dispatcher layer composable over the existing pinned child
tools. Preserve the existing network policy and cancellation/deadline
checks. Supply the parent with the exact wiring for both foreground and
background Explore and for discovery when the helper is installed.
General must retain an empty tool grant. Parent owns the shared
Captain transport and E2E. Check success, unavailable helper, and
scoped overflow with disposable data. Report starter usefulness and gaps.
