# Pinned CodeDB for Verify

Read AGENTS.md and shared briefs guidance. Own the Verify domain CodeDB
adapter, Verify transport/provider hooks needed for it, and focused tests.
Parent owns final integration and Iroh E2E.

Start from `apps/host-blood/src/missions/verify/codedb_access.blood`
and its `VerifyCodeDbAccess.grant`. Bind the reviewer to the exact combined
candidate selected by delivery, reusing the pinned scanner backend and
Code Mode declarations. Use a Host-issued turn scope. Only reviewer tools
allowed by the Rust Verify role may be granted. Compare the Rust Verify
runtime and CodeDB pin adapter. Exercise a pinned symbol, a newer worktree
symbol that must not appear, stale scope, and a foreign Project. If the
scanner is unavailable, preserve working Verify behavior. No translator
applies to service and provider wiring. Report integration hooks and checks.
