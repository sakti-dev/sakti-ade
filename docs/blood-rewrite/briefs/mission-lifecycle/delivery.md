# Shared delivery scheduler

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/transport/multi_runtime.blood` | New delivery request and existing fallback. |
| `apps/host-blood/src/missions/work_slices/multi_scheduler.blood` | Scheduler admission and frozen Project pins. |
| `apps/host-blood/src/transport/build_runtime.blood` | Legacy request shape and fallback behavior. |
| `apps/host-blood/tests/{plan_to_delivery,projects_parity}.py` | Public new and legacy scenarios. |

Own `multi_runtime.blood`, `build_runtime.blood` if needed, and delivery
routing tests. The canonical new request is `{request_id, revision}`.
Trace and prove it reaches the same scheduler for a single registered
Project and for several. Preserve explicit legacy approval compatibility,
including legacy Build reads, workers, receipts and same-request replay.
If canonical one-Project admission already works, avoid gratuitous
routing changes and add focused evidence through the normal service or
wire entry point. Close any cross-scheduler double-authorization gaps
with the same durable admission fence. Coordinate schema/scheduler
edits with the parent and the adjustment lane. Keep fake ACP process
tests and combined acceptance with the parent. First test that one
Project uses the delivery graph and a legacy approval does not enqueue
a duplicate Build.
