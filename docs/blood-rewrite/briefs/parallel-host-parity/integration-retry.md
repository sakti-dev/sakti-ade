# Retry inherited Rust integration

Read AGENTS.md and shared briefs guidance. Own the Blood integration domain
and focused tests. Parent owns final Iroh acceptance.

Start at `apps/host-blood/src/missions/integration/inventory.blood` and
reuse the in-place `retry_legacy_operation` projection. Compare Rust
`missions/integration/store.rs`, scheduler and Reylo wi_current/wi_retries
schema. Adopt failed eligible work from the current Rust attempt and its
original Git pins; preserve replay and request conflicts. Do not queue a
retry for an already integrated, superseded, or stale attempt. Reuse
existing idempotent Git integration machinery. Test with actual shared
schema and a disposable checkout, including stale pin and duplicate
submission. No translator applies to mixed SQL and Git orchestration.
Report the acceptance fixture and any needed parent wiring.
