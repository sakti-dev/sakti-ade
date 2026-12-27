# Completed Mission Leader grant

Existing live Build Leader takeover and ordinary Specify are verified.
The remaining case is a Leader turn on a completed Mission. In Rust review
`apps/host/src/missions/specify/{bindings,context}.rs` where the role becomes
`LeaderDone`, then compare the actual dispatcher and capabilities.

Own Blood `missions/specify/live_leader_runtime.blood`, `run.blood`, and
adjacent focused tests. Reuse `turn_authority` as the in-place starter.
Port the completed-phase classification and the live read-only grant using
existing callable tools where they match Rust. Verify completion, denial of
writes and takeover, and refusal outside scope. Keep active Build, Verify
and recovery advisory behavior stable. Record tools that lack a dispatcher.
Parent runs compilation and fake ACP E2E. No commit.
