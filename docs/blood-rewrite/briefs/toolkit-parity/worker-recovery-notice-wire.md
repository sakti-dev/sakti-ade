# Worker recovery notice read route

Extend `worker_recovery_notice_route_matches` in
`apps/host-blood/src/transport/worker_recovery_notice_wire.blood`.
Port the read-only Rust endpoint from
`apps/host/src/workers/recovery/http.rs` and `store.rs::read`. Start at
`bfb62da1` for the notice schema and verified startup behavior. Read the
existing notice rows without changing state. Preserve Mission, Work Slice
and attempt fencing, error mapping and bounded advice decoding.

Implement and test the route seam for
`{"method":"GET","path":"/v1/missions/<mission>/work-slices/<slice>/attempts/<attempt>/recovery"}`.
Cover missing and foreign identifiers, unsupported method, no notice,
and persisted advice. Own the new module and its focused tests. Parent
owns dispatch registration, scheduler, and E2E. Follow shared build
limits. No translator needed for wire and SQL composition.
