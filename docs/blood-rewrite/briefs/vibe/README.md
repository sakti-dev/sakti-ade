# Wave 3 — Managed Vibe Parity Helpers (Checklist `5c`)

**Assignment:** Implementation only. Edit **only** these four new files under `apps/host-blood/src/harnesses/providers/vibe/`:
- `continuity.blood`
- `plan.blood`
- `codedb.blood`
- `command.blood`

Do **not** edit `acp.blood`, any test file, `MAP.md`, `PROGRESS.md`, `managed_adapter.blood`, or any Pi/Codex file. Do **not** run `cargo`, `forge`, `blood test`, or `blood build`.

## Artifacts

| Artifact | What to use |
| --- | --- |
| Starter: `apps/host-blood/src/harnesses/providers/vibe/continuity.blood` | Complete `vibe_continuity_valid_id` matching `vibe/continuity.rs`. Keep `vibe_continuity_delivery_allowed`, `vibe_continuity_env_value`, `vibe_continuity_account_domain`. |
| Starter: `apps/host-blood/src/harnesses/providers/vibe/plan.blood` | Complete `vibe_plan_identity` and `vibe_plan_snapshot_path_valid` matching `vibe/plan.rs`. Keep `vibe_plan_snapshot_size_ok`. |
| Starter: `apps/host-blood/src/harnesses/providers/vibe/codedb.blood` | Complete `vibe_codedb_registration_json` matching `vibe/worker/codedb.rs`. Keep `VIBE_CODEDB_TOOLS`, `vibe_codedb_guided`, `vibe_codedb_version_supported`. |
| Starter: `apps/host-blood/src/harnesses/providers/vibe/command.blood` | Complete `vibe_command_descriptor_valid` and `vibe_command_request_valid` matching `vibe/worker/command.rs`. Keep `vibe_command_socket_path_fits`. |
| Rust references (read-only) | `apps/host/src/harnesses/providers/vibe/continuity.rs`, `plan.rs`, `worker/codedb.rs`, `worker/command.rs`. |
| Blood conventions (read-only) | `apps/host-blood/src/harnesses/providers/codex/{plan,client}.blood` and `pi/profile_identity.blood`. |

## Important Blood rules
- Use `if expr is .Some(x)` (no `if let`), no `as` cast (use `.to_u64()`), explicit `.clone()` on borrowed read params when returning/storing.
- Use `try expr` / `catch` for fallible calls (`std.json.decode`, `std.text.find`, `std.num.parse_u64`).
- Keep `namespace host_blood.harnesses.providers.vibe` at the top of every file.
- Do not modify `acp.blood` or any file outside the four listed above.

## Handoff format
Summarize each file and function implemented plus any edge cases or Rust differences noticed.
