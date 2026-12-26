# Worker attempt history, detail and blockers

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/workers/attempt_details/keys.blood` | Keep the translated `valid_slice_id` guard and use it for route admission. |
| `.scratch/blood-rewrite/host-visibility/typed/port.blood`, `translation.json` | Typed output for the Rust `slice_id` predicate. One emitted, zero blocked, zero diagnostics. |
| `apps/host-blood/src/transport/worker_attempt_details_wire.blood` | Implement `worker_attempt_details_route` and add focused wire tests. |
| `apps/host/src/workers/attempt_details/{http,store}.rs` | Port route, query shape, paged attempts, bounded details and blocker semantics. |
| `apps/host-blood/src/missions/work_slices/multi_scheduler.blood` | Read Blood attempt and outcome schema there. Use a new file under `src/workers/attempt_details/`. |

Start with `{"method":"GET","path":"/v1/missions/11111111-1111-4111-8111-111111111111/work-slices/api/attempts?limit=1"}`
using a fixture with two real persisted attempt rows. Implement the
history, attempt detail and Mission worker blockers routes including
strict query rules and ownership checks. Include both Blood and Rust
state where the table layouts differ. Active, interrupted and terminal
outcomes must use durable attempt IDs and stable ordering. Read a
single coherent snapshot. Keep provider details bounded and use the
existing public allowlists. Cover attempts belonging to a different
slice, invalid cursor, and known Mission with no attempts. Define
projection values from actual durable state.
