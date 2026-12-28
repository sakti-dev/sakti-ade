# Wave 2b — Native Codex Live Session & Adapter (Checklist `5b`)

**Assignment:** Implementation only. Edit **only** `apps/host-blood/src/harnesses/providers/codex/session.blood` (you may read the other `codex/*.blood` files and `pi/adapter.blood`, do **not** edit them). Do **not** edit tests, `MAP.md`, `PROGRESS.md`, `managed_adapter.blood`, or any Vibe/Pi file. Do **not** run `cargo`, `forge`, `blood test`, or `blood build`.

## Artifacts

| Artifact | What to use |
| --- | --- |
| Starter: `apps/host-blood/src/harnesses/providers/codex/session.blood` | Complete `codex_adapter_resolve` (options check), `codex_idle_notice_ok`, `codex_adapter_start`, and `codex_adapter_next`. Keep `CodexAdapterState`, `codex_adapter_new`, `codex_adapter_release`, `codex_adapter_close`, and `layer Codex.WithProgram`. |
| Existing Codex pure helpers (read-only) | `apps/host-blood/src/harnesses/providers/codex/{transport,turn,client}.blood` (`codex_classify_frame`, `codex_deny_response_json`, `codex_map_rpc_error_code`, `codex_turn_failure`, `codex_retry_counts`, `codex_owner_matches`, `codex_owner_update_ok`, `codex_admit_codemode_item`, `codex_valid_token`, `codex_allowed_item_type`). |
| Compiling Blood reference (read-only) | `apps/host-blood/src/harnesses/providers/pi/adapter.blood` (shows exact `std.sys.IoChild`, `move`/`mut` linearity, `ps_reap`, `pa_poll_frame` patterns that pass `blood check`). |
| Rust references (read-only) | `apps/host/src/harnesses/providers/codex/client/{mod.rs,transport.rs,turn.rs}`. |

## Important Blood rules
- `std.sys.IoChild` is **linear**: whenever you move `child` out of `st.child`, ALWAYS put it back with `st.child = .Some(move child)` or consume it with `std.sys.IoChild.abort(move child)` on every branch!
- Overwriting `st.child` when it holds a linear value fails the checker; move the old value out first (`let old = move st.child; match move old { .Some(c) => std.sys.IoChild.abort(move c), .None => () }`).
- Use `if expr is .Some(x)` (no `if let`), no `as` cast (use `.to_u64()`), explicit `.clone()` on borrowed read params when returning/storing.
- Use `match move old` (not `if old is .Some(...)`) when consuming linear values.
- Use `try { ...? }` only with `?` or `fail` inside, and match/type-annotate `Result<T, E>` explicitly.
- Keep `namespace host_blood.harnesses.providers.codex`.

## Exact contracts to finish
1. **`codex_adapter_resolve`:**
   - Reject options outside `reasoning_effort`, `reasoning-effort`, `effort`, `thought_level`, `thinking_level`, `thinkingLevel`, `thinking`, or invalid token values (<= 256 bytes, trimmed, no control chars). At most 1 reasoning option.
2. **`codex_idle_notice_ok`:**
   - Port `Client::idle` from `apps/host/src/harnesses/providers/codex/client/mod.rs:146-240`.
   - `account/updated` -> `codex_owner_update_ok`.
   - `account/login/completed` | `account/logout/completed` -> `AuthRequired`.
   - `thread/started` -> check `thread.id == thread_id` and optional `thread.status.type == "idle"`.
   - `thread/archived` | `thread/closed` | `thread/unarchived` | `thread/rolledBack` -> `PolicyUnsupported`.
   - `thread/status/changed` | `thread/tokenUsage/updated` | `thread/name/updated` | `thread/goal/cleared` -> check `threadId == thread_id`.
   - `mcpServer/startupStatus/updated` -> reject in `Restricted`, or in `Codemode` when `name != "sakti"`.
   - `configWarning` -> in strict policy allow only the bundled bubblewrap fallback (`details` null/absent, `path` null/absent, summary contains `"could not find bubblewrap on PATH"` and `"bundled bubblewrap"`).
   - `error` -> `codex_turn_failure`.
   - `turn/started` | `turn/completed` | `item/started` | `item/completed` | `item/agentMessage/delta` -> `Protocol`.
   - Forbidden `item/*` prefixes (`item/commandExecution/`, `item/fileChange/`, `item/dynamicToolCall/`, `item/hook/`, plus `item/mcpToolCall/` in Restricted, plus `item/webSearch/` when `!allow_web_search`).
3. **`codex_adapter_start`:**
   - Reject active run, empty `request_id`/`text`, or `text.len() > CX_MAX_PROMPT_BYTES`.
   - Spawn `executable` with `args` in `cwd` (`std.sys.command`, `std.sys.in_dir`, `std.sys.arg`, `std.sys.spawn_io`).
   - Issue `initialize` (`{"id":1,"method":"initialize","params":{"clientInfo":{"name":"sakti-blood-host","version":"0.1.0"},"capabilities":{"experimentalApi":false}}}`), await matching reply (denying any server request with `codex_deny_response_json` and failing `Unavailable`).
   - Issue `thread/start` (`{"id":2,"method":"thread/start","params":{}}`), capture `result.thread.id` into `st.thread_id`.
   - Issue `turn/start` (`{"id":3,"method":"turn/start","params":{"threadId":...,"input":[{"type":"text","text":...}]}}`), optionally capturing `result.turn.id` if present.
   - Store `st.run_id = "codex-run-${seq}"`, `st.phase = .Active`, `st.turn_deadline`. On any setup failure, abort the child cleanly before returning `Err`.
4. **`codex_adapter_next`:**
   - Return `.Completed` if `st.phase is .Completed`, fail `.Failed` on wrong `run_id` or `.Idle`/`.Failed`, fail `.TimedOut` past `st.turn_deadline`.
   - Poll bounded NDJSON frame via `std.sys.IoChild.read_stdout_within` into `st.pending`; return `.Pending` on timeout or empty 0-wait poll.
   - Classify each frame with `codex_classify_frame`.
   - On `Request`: send `codex_deny_response_json`; fail `.Failed` (unless `item/tool/call` in `Codemode` policy, where continue).
   - On `Notice`:
     - `item/agentMessage/delta`: read `params.delta` (string), enforce `CX_MAX_OUTPUT_BYTES`, return `.TextDelta(delta)`.
     - `item/started` | `item/completed`: check `params.item.type` with `codex_admit_codemode_item` (in `Codemode`) or `codex_allowed_item_type` (in `Restricted`).
     - `turn/completed`: check `params.turn.status` — if `"failed"`, abort child and fail mapped error from `codex_turn_failure(params.turn.error)`; otherwise abort/reap cleanly, mark `st.phase = .Completed`, return `.Completed`.
     - `error`: map with `codex_turn_failure` and fail.
     - Other notices: validate via `codex_idle_notice_ok` when appropriate or continue.

## Handoff format
Summarize each function implemented and any Blood linearity/syntax edge case to watch during `blood check`.
