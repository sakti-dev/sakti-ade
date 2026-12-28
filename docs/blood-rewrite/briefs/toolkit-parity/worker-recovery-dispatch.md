# Worker recovery dispatch cycle

Read the shared brief guide. Use the adviser seam and pre-launch recheck
already in `apps/host-blood/src/workers/recovery_dispatch.blood`.
Port the one-cycle orchestration from `run_pending` in
`apps/host/src/workers/recovery/mod.rs`. Compose the existing
`worker_recovery_scan`, `worker_recovery_claim`, recheck and publication.
Startup parking already landed in `bfb62da1`.

Implement `worker_recovery_tick(db_path: str, cursor: str)` with an explicit
result giving the next cursor and whether to continue immediately, wait,
or stop. Run at most one advisory turn per tick. Check cancellation before
scanning and claiming and discard any advice received after cancellation.
Settle a claimed notice once through the existing publication function.
An already retired claim is never replayed. Keep provider binding,
scheduling interval, startup parking, Iroh routes and E2E with the parent.

Own only the starter and an adjacent focused test. Use the existing
notice fixture patterns for one live claim, one idle tick, and cancellation
around the adviser. The parent runs builds and E2E. This slice composes
Blood services and SQLite functions, so use the in-place starter.
