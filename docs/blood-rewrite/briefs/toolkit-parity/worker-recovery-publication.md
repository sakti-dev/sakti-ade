# Worker recovery notice publication

The scan, claim and startup parking landed in `bfb62da1`. Continue from the
`WORKER_RECOVERY_PUBLISH_SQL` starter in
`apps/host-blood/src/workers/recovery_notice_store.blood`.

Port `still_claimed_sqlx` and `publish_sqlx` from
`apps/host/src/workers/recovery/store.rs`. Bind the original claim and
current owner evidence, recheck before launch, and use an immediate
transaction to publish validated canonical advice or mark the dispatch
unavailable or stale. Return the exact claim contract the scheduler needs.
Cover retired claims, duplicate publication and persisted advice using the
existing adjacent notice store fixture. Preserve the verified startup path.

Own the notice store and its tests. Parent owns scheduler, Assessment
launch, Iroh, and compilation. This is a SQL transaction port.
