# Build Leader approval mode decision route

Use the existing `codemode_approval_route` in
`apps/host-blood/src/transport/codemode_approval_wire.blood` as the starter.
It parses and validates `switch_mode` and currently answers
`permission_mode_unavailable`. Route eligible Build Leader tickets through
`decide_live_approval` with `LeaderApprovalAuthority` or a narrower
receipt-scoped persistence layer backed by `leader_approval_persist_mode_tx`.
Preserve the existing response for other roles and validate the actual
lease and scope inside the decision transaction. Keep the route free of
tool execution.

Own the wire module and adjacent wire tests. Reuse the current strict
wire tests and the disposable Leader approval fixture as references.
Exercise the real envelope at the route seam, including successful mode
switch, stale refusal and an unrelated Worker receipt. Parent owns live
script integration and headless Iroh. This slice is transport wiring.
