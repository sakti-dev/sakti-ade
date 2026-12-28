# Brief — Harness Follow-up #6: Vibe Worker Session (`worker_session.blood`)

Implementation only. Do NOT edit tests, run `cargo`/`forge`/`blood` commands, or modify any file outside `apps/host-blood/src/harnesses/providers/vibe/worker_session.blood`.

## Artifacts

| Artifact | What to use |
| --- | --- |
| Starter module | `apps/host-blood/src/harnesses/providers/vibe/worker_session.blood` — fill in all `TODO(#6)` functions while keeping existing signatures and public types. |
| Rust reference | `apps/host/src/harnesses/providers/vibe/worker_session.rs` (lines 1-406) |
| Existing Blood helpers | `apps/host-blood/src/harnesses/providers/vibe/{continuity,plan,codedb,command}.blood`, `apps/host-blood/src/harnesses/disk.blood` |

## Requirements

Implement in `host_blood.harnesses.providers.vibe`, keeping `VIBE_WORKER_CONFORMANT_PINS` empty (preserving Rust's safety boundary — do NOT invent conformant pins!):
1. Constants:
   - `VIBE_WORKER_ADAPTER = "mistral-vibe"`
   - `VIBE_WORKER_OPTION = "thinking"`
   - `VIBE_WORKER_SNAPSHOT_FILE = "vibe-checkpoint.json"`
   - `VIBE_WORKER_SERIALIZED_LIMIT = 16 * 1024 * 1024`
   - `VIBE_WORKER_CONFORMANT_PINS: [str; 0] = []`
2. `vibe_worker_valid_id(id)`:
   - Non-nil canonical lowercase hyphenated UUID (reuse `vibe_continuity_valid_id` AND reject `"00000000-0000-0000-0000-000000000000"`).
3. `vibe_worker_snapshot_path_set_valid(files: Vec<(str, str)>) -> bool`:
   - Enforce `VIBE_PLAN_MAX_FILES` and `VIBE_PLAN_SNAPSHOT_LIMIT` using `vibe_plan_snapshot_size_ok`, validate every key with `vibe_plan_snapshot_path_valid`, and reject duplicate keys.
4. `vibe_worker_snapshot_configuration_ok(files, model, thinking) -> bool`:
   - Port `snapshot_configuration` (`worker_session.rs:84-106`):
     - Read `CURRENT` (reject duplicate JSON keys!) → `generation`
     - Read `generations/<generation>/runtime-state.json` (reject duplicate keys!)
     - Require `storage_lifetime == "persistent"`, `session_metadata.active_model == model`, `session_metadata.reasoning_effort == thinking`.
5. `vibe_worker_settled_results(files, session_id) -> Option<Vec<str>>`:
   - Exact port of `settled_results` (`worker_session.rs:113-189`):
     - Reject duplicate JSON keys in every decoded file.
     - Verify `turn.type == "terminal"`, `turn.outcome.type == "completed"`, `manifest.session_id == session_id`.
     - Concatenate chunk messages listed in `manifest.checkpoint.chunks` (`chunks/<digest>.json`) followed by `checkpoint.context.messages`.
     - Verify every row has `row.turn_id == turn.turn_id`, starts with single `"user"` role, allows only `"assistant"` `tool_call`s named `"sakti_codemode"` with unique valid token IDs, and matching `"tool"` rows with `name == "sakti_codemode"`, `outcome == "success"`, single content text JSON `{"script_id":"<valid_id>","status":"completed"}`.
     - Return `Some(scripts)` iff `offered && pending.is_empty()`.
6. `vibe_worker_checkpoint_valid(raw_json, session_id, expected_model, expected_thinking, expected_selection_json) -> bool`:
   - Validate serialized size `<= VIBE_WORKER_SERIALIZED_LIMIT`, `session_id` valid & matching, `effective_model == Some(expected_model)`, `profile` is 64 ASCII hex digits, `selection` JSON matches, snapshot path set valid, and `vibe_worker_snapshot_configuration_ok` holds.
7. `vibe_worker_account_domain(domain_json, profile_stamp) -> str`:
   - Return `["sakti.vibe.worker.v1",<domain_json>,<profile_stamp_json>]`.
8. `vibe_worker_continuity_marker(snapshot_session_id: Option<str>) -> Option<str>`:
   - `.None` → `.Some("new")`; `.Some(id)` → `.Some(id)` if `vibe_worker_valid_id(id)` else `.None`.
9. `vibe_worker_is_pinned(version: str) -> bool`:
   - Always returns `false` while `VIBE_WORKER_CONFORMANT_PINS` is empty.

## Blood syntax reminders
- Use `if expr is .Some(x)` (never `if let`), no `as` casts, `.clone()` on borrowed `str`.
- For duplicate-key rejection, mirror the `std.json.Cursor` helper from `apps/host-blood/src/harnesses/providers/codex/transport.blood`.
- Do NOT edit `acp.blood`, `continuity.blood`, `plan.blood`, `codedb.blood`, or `command.blood`.
