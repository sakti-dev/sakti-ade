# Mission composer permission preference

Read `AGENTS.md` and the shared briefs guidance. Own domain storage and a
dedicated Mission permission wire handler. Parent owns Iroh dispatch and E2E.

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/missions/approval/permission_preference.blood` | Start from `MissionPermissionPick` and the canonical override write. |
| `apps/host/src/missions/approval/http.rs` | Match `/v1/missions/{id}/permission-mode`, including the active Build update and authority callback. |
| `apps/host-blood/src/missions/delivery/permissions.blood` | Reuse effective mode, stale session grant invalidation and transaction semantics as applicable. |
| `apps/host-blood/src/transport/recovery_runtime.blood` | Keep the existing Worker permission action separate. |

Example `{"method":"PUT","path":"/v1/missions/<id>/permission-mode","body":{"permission_mode":"accept_edits"}}`.
Preserve Rust and Blood effective readback for existing records. Test mode
updates before and during Build, scope to one Mission, old approval grants
retired safely, strict payload and appropriate refusal for a missing Mission.
Report any live worker continuation hooks still missing. This is SQLite and
authority wiring without a suitable translator input. Coordinate builds.
