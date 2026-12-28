# Build Leader approval session identity audit

The approval store has exact-action session grants, but the Build Leader
runtime currently has no native session ID in its lease. Trace Rust
`apps/host/src/toolkits/codemode/approvals.rs` and Blood
`apps/host-blood/src/missions/specify/run.blood`,
`src/transport/role_web_fetch_runtime.blood` under the Blood package, and
the Vibe ACP session lifecycle. Identify the earliest trustworthy existing
session identity, its lifetime across scripts and turns, and invalidation
on mode switch, cancellation, and restart. Implement the authenticated ACP
identity path into the live Build Leader lease. Cover reuse and refusal in
focused tests. Own provider-to-Leader plumbing. Leave the approval store
and event projection to the journal worker and flag shared seams.
The parent runs E2E. Translation does not apply to the adapter wiring.
