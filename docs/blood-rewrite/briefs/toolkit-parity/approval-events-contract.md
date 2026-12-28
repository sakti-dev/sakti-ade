# Approval event journal audit

The public Build Leader conversation already exposes the current card in
`cb3dd48d`. Trace Rust `approval_pending`, `approval_resolved`, and
`tool_session_approved` from `apps/host/src/toolkits/codemode/port.rs` into its
replay stream. Compare the Blood approval transactions and Iroh
subscription journal. Identify exactly where to append each event so that
retries, timeout, mode switch, and restart neither lose nor duplicate it.
Implement pending and resolved card events through the existing Specify
stream and approval transactions. Cover delivery, replay, and interruption
in focused tests. Own the journal, event types, and approval store hooks.
The session grant worker owns identity propagation. The parent runs E2E.
Translation does not apply to the journal wiring.
