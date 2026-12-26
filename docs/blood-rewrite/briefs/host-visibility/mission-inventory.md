# Mission and proposal inventory

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/transport/mission_inventory_wire.blood` | Implement `mission_inventory_route` for GET on the two collection paths. Existing proposal writes continue through the current handler. |
| `apps/host-blood/src/missions/approval/approval.blood` | Existing proposal decode, stores and persisted layouts. Own a separate `inventory.blood` unless a narrow decoder extraction is needed. |
| `apps/host/src/missions/approval/http.rs` | `Page`, `proposals`, `missions` and `mission_detail` define observable pagination and shape. |
| `apps/host/src/missions/approval/board.rs` | Board projections, including Project onboarding, Delivery and phase. Preserve existing Blood detail fields used by callers. |

First wire check sends `{"method":"GET","path":"/v1/mission-proposals?limit=1"}`
and expects 200 with `proposals` and `next_cursor`. Add GET
`/v1/missions` including `view=board`. Use stable sequence order and
cursor validation against the requested scope. Cover a mixed
onboarding/Delivery collection, follow-up page, origin-filtered
proposal page, unknown cursor and empty results. Use Rust and Blood
proposal data where layouts differ. Commands creating or revising
proposals remain in their current route. Report remaining projection
field differences explicitly. Translation candidate inspection found
SQL/serde/polymorphic projection and no independent helper worth
extracting from this lane.
