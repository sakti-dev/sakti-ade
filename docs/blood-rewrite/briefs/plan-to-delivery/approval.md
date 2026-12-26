# Plan evidence and Mission approval

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/missions/approval/contract.blood` | Implement `Missions.Sqlite(path)`. |
| `apps/host-blood/src/plan/store.blood` | Read completed turn and effective Project scope by Plan request ID. |
| `apps/host/src/missions/approval/http.rs` and `apps/host/reylo/schema.sql` | Reference proposal and approval semantics and existing durable rows. |

Own `missions/approval/approval.blood` and colocated tests. Use Plan Store
and Project Store through effects. Validate distinct registered Projects
within the completed Plan turn's scope, canonical UUIDs and bounded text.
Save proposal revision 1 and Plan source. Persist exact request replay,
with conflict on changed payload, across restart. Approve the exact revision
into existing Mission approval and ordered member rows in one transaction.
Use a fresh UUID for Mission/conversation and the managed Plan selection.
Do not create a Specify revision or Build during approval. Outline additive
schema in a constant for the coordinator. First test: two members, exact
replay, and refusal of a changed request or stale revision.
