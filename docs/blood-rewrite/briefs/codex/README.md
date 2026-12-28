# Wave 2 — Native Codex Harness (Checklist `5b`)

**Assignment:** Implementation only. Do **not** edit test files, fixtures, `MAP.md`, `PROGRESS.md`, `agents/adapter.blood`, or `managed_adapter.blood`, and do **not** run `cargo`, `forge`, `blood test`, or `blood build`. The integration owner handles tests, builds, verification, and wiring.

## Artifacts

| Artifact | What to use |
| --- | --- |
| Starter: `apps/host-blood/src/harnesses/providers/codex/release.blood` | Complete `codex_validate_package_manifest` and `codex_archive_entry_allowed` (fix the `while` loop mutability if needed). Keep `codex_release_asset`, `codex_verify_archive_sha`, and `codex_preflight_version_ok`. |
| Starter: `apps/host-blood/src/harnesses/providers/codex/plan.blood` | Complete `codex_rollout_valid` and `codex_rollout_continuity_valid` matching Rust `plan.rs`. Keep `codex_binding_domain` and `codex_role_allows_replacement`. |
| Starter: `apps/host-blood/src/harnesses/providers/codex/transport.blood` | Complete `codex_classify_frame`, `codex_deny_response_json`, and `codex_resume_error_reason` matching Rust `client/transport.rs`. Keep `codex_valid_token` and `codex_map_rpc_error_code`. |
| Starter: `apps/host-blood/src/harnesses/providers/codex/turn.blood` | Complete `codex_turn_failure` and `codex_retry_counts` matching Rust `client/turn.rs`. Keep `codex_allowed_item_type`. |
| Starter: `apps/host-blood/src/harnesses/providers/codex/client.blood` | Complete `codex_owner_matches`, `codex_owner_update_ok`, and `codex_verify_sakti_codemode_inventory` matching Rust `client/mod.rs`. Keep `codex_admit_codemode_item`, `codex_policy_is_strict`, `codex_policy_is_codemode`. |
| Rust references | `apps/host/src/harnesses/providers/codex/release.rs`, `plan.rs`, `client/transport.rs`, `client/turn.rs`, `client/mod.rs`, `client/tests.rs` (read-only). |
| Blood conventions & JSON helpers | `apps/host-blood/src/harnesses/providers/pi/profile_identity.blood`, `wire.blood`, `mod.blood`, `session.blood` (note: do **not** edit Pi files; copy small local helpers or use `std.json.Cursor` / `std.json.decode`). |

## Important Blood syntax reminders
- Use `if expr is .Some(x)` (Blood has no `if let`).
- No `as` cast operator (use `.to_u64()`, `.to_u32()`, `.to_i64()`).
- Read parameters are borrowed — use `.clone()` when moving a field or parameter into an owned return value or struct.
- Use `try expr` / `catch { ... }` for fallible std calls (`std.text.find`, `std.num.parse_u64`, `std.json.decode`).
- Keep `///` doc comments attached directly to a declaration (no blank lines between `///` and `pub fn`).
- Keep `namespace host_blood.harnesses.providers.codex` at the top of every file.
- Do not modify files outside `apps/host-blood/src/harnesses/providers/codex/`.

## Exact contracts to finish

1. **`release.blood`:**
   - `codex_validate_package_manifest(manifest_json, target)`: decode JSON; require `version == CODEX_VERSION`, `target == target`, `entrypoint == CODEX_BINARIES[0]`.
   - `codex_archive_entry_allowed(index, name, is_dir, is_file, size, total_so_far)`: enforce `index < 8192`, `name.len() <= 1024`, no `\\`, `:`, or control chars, no empty/absolute/`..` path components, `is_dir || is_file`, for files `size <= 384 * 1024 * 1024`, checked overflow for `total_so_far + size <= CODEX_EXPANDED_LIMIT`. Return `.Some(new_total)` when allowed, `.None` otherwise.
   - Check `codex_preflight_version_ok`: ensure loop index `start` behaves correctly (Blood allows reassigning `let` locals inside a function).

2. **`plan.blood`:**
   - `codex_rollout_valid(rollout, cwd, id)`: split `rollout.path` on `/` into exactly 5 components `[sessions, YYYY, MM, DD, file]`; validate `sessions == "sessions"`, digit lengths `4/2/2`, `file` starts with `"rollout-"` and ends with `"-${id}.jsonl"`, `id` is canonical lowercase UUID (`std.Uuid.parse` + `std.Uuid.text(u) == id`), `rollout.text.len() <= CODEX_ROLLOUT_LIMIT`, ends with `"\n"`, first line JSON has `type == "session_meta"`, `payload.id == id`, `payload.cwd == cwd`, `payload.forked_from_id` null/absent.
   - `codex_rollout_continuity_valid(rollout, cwd, id)`: validate header (`type == "session_meta"`, `payload.id == id`, `payload.model_provider == "openai"`, `payload.forked_from_id` null/absent, `payload.cwd == cwd`) and every subsequent line (object `payload`, `type` non-empty <= 256 and `!= "session_meta"`, `payload.forked_from_id` null/absent, optional `session_id`/`thread_id == id`, optional `model_provider == "openai"`, if `type == "turn_context"` or `payload.cwd` present then `payload.cwd == cwd`), and at least 1 row after header. Reject duplicate JSON keys in objects (check keys seen via `std.json.Cursor` `next_field`).

3. **`transport.blood`:**
   - `codex_classify_frame(frame_json)`: valid JSON object, optional `jsonrpc == "2.0"`; disambiguate `method` (no `result`/`error`, valid token method, optional valid id -> `Request` vs `Notice`) vs reply (no `method`, no `params`, valid id, strictly one of `result`/`error` -> `Reply`). Valid id is integer (`i64`) or `codex_valid_token(str)`.
   - `codex_deny_response_json(id_raw, method)`: exact JSON replies matching `client/transport.rs:92-120`.
   - `codex_resume_error_reason(thread, message)`: exact case-insensitive classification matching `client/transport.rs:300-318` (`resume_unconfirmed`, `resume_archived`, `resume_closing`, `resume_active_writer`, `resume_history_missing`).

4. **`turn.blood`:**
   - `codex_turn_failure(error_json)`: inspect `codexErrorInfo` string (`unauthorized`/`authenticationFailed` -> `AuthRequired`, `modelCap`/`badRequest` -> `UnsupportedConfiguration`) or nested `httpConnectionFailed.httpStatusCode` (`401`/`403` -> `AuthRequired`), else `ProviderFailed`.
   - `codex_retry_counts(message, previous)`: split on first `/`, read trailing ASCII digits on left and leading ASCII digits on right; return `(attempt, .Some(limit))` when `0 < attempt <= limit`, else `(previous + 1u32, .None)`.

5. **`client.blood`:**
   - `codex_owner_matches(owner, reply_json)`: `requiresOpenaiAuth == true`, `account.type == "chatgpt"`, `userId == owner.user`, `workspaceRouting` null/absent OR `workspaceRouting.chatgptAccountId == owner.workspace`.
   - `codex_owner_update_ok(owner, params_json, verified)`: port `Owner::update` from `client/mod.rs:67-82`.
   - `codex_verify_sakti_codemode_inventory(response_json)`: `nextCursor` null/absent, `data` is array of length 1 with `name == "sakti"`, `toolsError` null/absent, `tools` object has exactly 1 key `"sakti_codemode"` whose value is an object with optional `name == "sakti_codemode"`.

## Handoff format
When done, summarize:
- Each file edited and each function implemented.
- Any edge case or Blood compiler uncertainty you noticed (since you are not running builds/tests).
