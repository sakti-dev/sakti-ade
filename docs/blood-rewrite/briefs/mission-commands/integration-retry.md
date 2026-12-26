# Worker integration retry

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/transport/integration_retry_wire.blood` | Implement the specific POST retry route. |
| `apps/host-blood/src/missions/integration/{inventory,multi_integrator,results}.blood` | Read attempt-scoped state, pinned tips and persisted receipts. Keep the snapshot handler unchanged. |
| `apps/host/src/missions/integration/{http,git,store}.rs` | Follow the tip fence, stale rejection, exact request replay and durable enqueue. |

Port POST `/v1/missions/{id}/worker-integrations/{attempt_id}/retry`
with a strict body containing the retry request ID. Use a real disposable
Git fixture with a failed integration. Recheck the concrete attempt,
scope and ref before admitting the retry. Assert an exact replay creates
one durable request and a changed ref or stale attempt produces a
conflict with no new Git effects. Deliver any schema addition as a
migration proposal for the parent. Translation is unsuitable for the
Git and SQLite transaction boundary.
