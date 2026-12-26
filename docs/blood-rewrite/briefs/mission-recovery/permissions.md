# Mission permission mode

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/missions/delivery/recovery_contract.blood` | Use the PermissionMode and PermissionModeRequest types. |
| `apps/host-blood/src/missions/delivery/permissions.blood` | Implement persistence with an additive table. |
| `apps/host/src/workers/execution/{http,dispatch}.rs` | Reference Mission mode selection and unsupported-mode behavior. |

Own the permissions module and its colocated tests. Implement
`set_permission_mode(path: str, mission_id: str, request: PermissionModeRequest) -> bool`
(true for fresh, false for exact replay) and
`permission_mode(path: str, mission_id: str) -> PermissionMode`, using Fs
and Clock if required, and delivery Error. Expose the schema constant
`MULTI_PERMISSION_SCHEMA` and initialize it idempotently in the setter so
old databases work. Existing Missions and unconfigured Missions inherit
FullAccess as in the Rust default. Verify Mission existence in the setter
even before Build, scope commands to Mission, and replay only an identical
request. Use an immediate write transaction. Reject mode changes while
any slice for the Mission is running. A dispatch reads the mode after
claim, before invoking the provider. Since the claim already owns a
running slot, concurrent changes will fail closed. The parent wires the
runtime and records unsupported_permission_mode without spawning ACP for
AskForApproval and AcceptEdits. First test defaults, restart persistence,
replay conflict, cross-Mission isolation, and active-worker rejection.
No useful typed Rust crate root here. Use the existing SQLite adapters as
the starter for storage and test fixture setup.
