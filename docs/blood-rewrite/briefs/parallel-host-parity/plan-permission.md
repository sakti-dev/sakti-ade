# Plan permission preference

Read `AGENTS.md` and shared briefs guidance. Implement domain persistence,
wire handler and focused tests. Parent owns integration and public Iroh.

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/plan/permission_mode.blood` | Start from `PermissionPick`. Use the same three wire variants as Rust. |
| `apps/host/src/http.rs` | Match GET and PUT `/v1/plan/permission-mode`. |
| `apps/host/src/plan/mod.rs` | Match `permission_preference` and the singleton `captain_identity` row. |
| `apps/host-blood/src/transport/plan_wire.blood` | Reference the Plan wire and DB routing. Put this handler in its own transport file for parent wiring. |

Match the default on a fresh migrated store, persistence across reopen,
strict payload shape and refusal when the stored mode cannot be decoded.
Example `{"method":"PUT","path":"/v1/plan/permission-mode","body":{"permission_mode":"accept_edits"}}`.
Verify no Worker or Mission permission row is affected. Identify how Rust
uses the preference at Plan launch and port any missing applicable behavior.
This is wire and SQLite service adaptation without a typed translator target.
Coordinate the shared build slot with the parent.
