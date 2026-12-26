# Mission permission readback

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/workers/restricted_contract.blood` | MissionPermissionHistory. |
| `apps/host-blood/src/workers/permission_store.blood` | Reuse existing safe PermissionView projection and live-generation rules. |
| `apps/host/src/workers/attempt_details/store.rs` | Reference history and current attempt boundaries. |

Own readback changes in permission_store.blood and colocated tests.
Expose `mission_permission_history(db_path: str, mission_id: str) ->
MissionPermissionHistory` with Fs/Clock and delivery.Error. Include
pending/allowed/denied/consumed/expired records, ordered newest first with
a documented bounded page size. Use one read snapshot for the projection.
Show attempt, generation, Project, tool and safe relative path. Keep
argument JSON and file contents out of the API. Preserve prior attempts
after restart and Retry. Keep current per-attempt list compatible. Parent
adds Iroh route. First test restart, generation changes, and cross-Mission
isolation. Coordinate with continuation if it needs a lookup.
