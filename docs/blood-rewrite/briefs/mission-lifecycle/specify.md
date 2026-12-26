# Specify controls and Build-bound recovery

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/missions/lifecycle/contract.blood` | Request types for Cancel, Save, and Recover. |
| `apps/host-blood/src/missions/specify/{contract,sqlite}.blood` | Existing turns, journal, revision and approval invariants. |
| `apps/host/src/missions/specify/{http,leader_recovery}.rs` | Reference operations and recovery boundary. |

Own `apps/host-blood/src/missions/specify/` and its colocated tests.
Expose `cancel_turn(path, mission_id, request, ts_ms) -> bool`,
`save_revision(path, mission_id, request, ts_ms) -> Review`, and
`recover_for_build(path, mission_id, request, ts_ms) -> TurnRecord`.
Use the matching lifecycle request structs, specify.StoreError, and
declare required capabilities. Cancel must discard staged proposals,
keep already committed text, and fence late publish from the canceled
turn. Save uses existing validation, expected revision and durable reply
on replay. A Build-authorized revision stays frozen. Recovery requires a
current matching Build and opens a bounded Specify conversation context
for that Build; it must not implicitly revise or invalidate the approved
Build, acquire a broader tool grant, or replay the interrupted tool
action. Scope request IDs to Mission and include payload in replay.
Coordinate the recovery runner capability and any required schema with
the coordinator. First tests cover staged cancel and stale approval after
a successful save. Provide additive schema as a named constant if needed.
