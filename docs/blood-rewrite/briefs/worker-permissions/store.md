# Durable decision store

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/workers/permission_contract.blood` | Run, action, status and answer types. |
| `apps/host-blood/src/missions/delivery/permissions.blood` | SQLite open, Mission replay and permission mode patterns. |
| `apps/host-blood/src/missions/work_slices/multi_scheduler.blood` | Current attempt generation and stop intent. |
| `apps/host/src/workers/execution/http.rs` | Operator endpoint and stale/one-shot behavior. |

Own `apps/host-blood/src/workers/permission_store.blood` and its
colocated tests. Implement these functions with delivery.Error and Fs/Clock
as needed. Prefix location is namespace `host_blood.workers`.

- `open_permission(db_path: str, run: PermissionRun, permission_id: str, action: PermissionAction) -> PermissionView`
- `list_permissions(db_path: str, mission_id: str, attempt_id: str) -> Vec<PermissionView>`
- `answer_permission(db_path: str, mission_id: str, attempt_id: str, permission_id: str, request: PermissionDecisionRequest) -> bool`
- `consume_permission(db_path: str, run: PermissionRun, permission_id: str, action: PermissionAction) -> PermissionStatus`

Answer returns true for accepted, false for exact replay. Reject reuse of
the same Mission/request ID with a different decision or identity.
Use an additive schema and immediate transactions. Validate current
claim identity, state, generation, effective mode, and absent stop intent
when opening, answering and consuming. Bind to exact args in SQLite,
exclude args from public views and reject oversized fields. Consuming
allowed atomically gives exactly one caller Allowed. Pending can be polled,
Denied stays denied, Expired never executes. Generations, pause, cancel and
restart can be projected as expired by joining live state; historical
Consumed/Denied records remain recognizable. No permission row can revive
a retired claim. First tests check replay, deny, one-shot consumption,
scope mismatch and expired generation. Coordinate API changes with parent.
