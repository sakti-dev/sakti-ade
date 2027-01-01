# Blood Host rewrite progress

See [MAP.md](MAP.md) for the inventory of Host capabilities to port.
For Toolkit follow-ups, start with the
[acceptance evidence](TOOLKIT-PARITY.md#acceptance-evidence-for-follow-up-waves).
It links verified operations to their fixtures and names the remaining
cases. Older entries below preserve the results of each wave.

## Current priority

- **Built-in skills (`codedb`, `specify`) & Verify external parity (`69249f7f` + `external_scan` hardening):**
  - `69249f7f` — moved embedded built-in skills (`codedb/SKILL.md`, `specify/SKILL.md`, `specify/references/orchestration-modes.md`) into `apps/host-blood/src/skills/builtins/` with `sync_builtins.py` (`--check`) generating `builtin_generated.blood` (no FFI `needs` propagation, standalone binary). Wired into `role_skill_tool`, `verify_skill_tool`, `read_skill_tool`, `render_tool_guidance`, and `sakti-run`. Extended Verify (`VerifyExternalCodeDbDispatcher`, `VerifyReviewEvidenceTools`) and `sakti-run` with external `read`/`ls` (absolute `path`) and RO `bash` (absolute `cwd`) alongside `codedb.*({ root })`, keeping `confirm_evidence()` un-satisfied for external calls.
  - Hardened `external_scan.blood` after GLM's 40-call trace exposed `ls` allowing `/`, `/home`, `$HOME`, and `/tmp`: blocked broad top-level roots on external `ls` and `.env`/`.env.*` (keeping `.env.example`/`.sample`/`.template`/`.dist` readable) on external `read`, with assertions in `worker_external_scan_tests.blood`.
  - **Verification:**
    - `python3 apps/host-blood/src/skills/builtins/sync_builtins.py --check` → ok
    - `blood check --all-errors` → `ok: check` (both repos); `worker_external_scan_tests` + `builtin_tests` → `5/5`; `builtin_tests` + `verify_reader_tests` + `run_cli_tests` + `prompt_context_tests` → `19/19`
    - Rebuilt `sakti-run`, `libhost_blood.so`, `sakti-host-blood`, and `sakti-eval`; `./target/debug/sakti-iroh-spike apps/host-blood/target/libhost_blood.so` → `Iroh health and unknown-request checks passed`.
    - Live evals (zero `SAKTI_SKILLS_DIR`, zero skill mocks):
      - `codedb_skill_unprompted_load`: `codex` Luna **PASS `1.0`** (`17,188 in`, `10.4s`); `pi` GLM **PASS `1.0`** (`5,359 in`, `10.8s`), both loaded `codedb` on their own initiative.
      - `verify_external_handoff`: `codex` Luna **2/2 (`1.0`, `1.0`)** (`26.8s`); `pi` GLM hardened `verify_catches_external_mismatch` **PASS `1.0`** (`5,559 in`, `13.7s`, `codedb_skill=true`, `ext_ws=true`).
      - `specify_propose` (real embedded `specify` skill, zero mocks): `codex` Luna **3/3 (`1.0`, `1.0`, `1.0`)** (`192,095 in`, `79.0s`, 0 errs).
  - **Resolved `plan_to_delivery.py` (`--toolkits` and `--agent-configuration`) + CI sync check:**
    - Added `.github/workflows/blood-host-check.yml` running `python3 apps/host-blood/src/skills/builtins/sync_builtins.py --check`.
    - Wired `WebReader.Helper` when `SAKTI_BLOOD_WEB_FETCH_HELPER` is set in `worker_web_fetch.blood` and `role_web_fetch_runtime.blood` (fixed DNS failure on `https://example.test/report`).
    - Added `apps/host-blood/src/transport/host_tick_threads.c` (4 pthread loops invoking `sakti_iroh_plan_tick(0|2|2|3+5)` via `dlsym(RTLD_DEFAULT, "blood_thread_enter"/"blood_thread_leave")`) wired in `package.blood` and `main.blood` (fixed slices staying `queued` in standalone `sakti-host-blood`).
    - Keyed `provision_worker_workspace`'s `repo_id` by `claim.build.base_commit[0..12]` and added `LayeredWorkspaceRead` (moved `ScriptDiscovery.Manifest` inside the `LayeredWorkspaceRead` `provide` block in `multi_runtime.blood`).
    - Fixed `workspace_layer.append_bwrap_overlay_args` (`apps/workspace-layer/src/bwrap.blood`) to use `--ro-bind` for single-layer read-only mounts (`bwrap --ro-overlay` requires >= 2 `--overlay-src` entries), which caused `acceptance-slice` `workspace_read_text("RESULT.md")` to return `not_found`.
    - Added `LayeredWorkerAccess` (read-only `FrozenBase` mount for `git.*`, `codedb.*`, and read-only bash pipe/replay), `LayeredCheckpoint` (`integration.seal_patch_ref` for `worker.complete`), `WorkerLayeredBashDispatcher` (`run_layered_bash` + `BashOutputStore` + `0400` `.bashlog` spool + read-only `pipe`/replay), `ProjectNames`-backed validation for `read`/`ls`/`write`/`edit`/`apply_patch`, and routed `workspace.edit_text`/`workspace.apply_patch`/`apply_patch` through `LayeredFiles`.
    - Fixed regression in `bash_output.blood` (`begin_bash_output`, introduced in `b49b3d19`): `if full { Some(evict_bash_output(...)) } else { fail Conflict }` → `else { Option.None }`.
    - Updated stale assertions in `plan_to_delivery.py` (`read_skill({})` built-in `codedb` entry, `script` namespace summary, `TOOLKIT.md == "updated\n"`, removed `PATCH-*.md`, and `ScriptProcess.Layered` `preview/*/u/SCRIPT-PROOF.md` isolation verified live with `toolkit-preview-proof-ok` + absent from merged `api/`).
    - Fixed `sakti-run` `max_tool_calls` double-counting in `merge_codemode_events` (`run_cli/main.blood`): when `observed` contains inner Code Mode `.ToolCallEvent`s, drop outer `tool_name == "sakti_codemode"` wrapper `.ToolCallEvent`s and recompute `trace.total_tool_calls` (unit-tested in `run_cli_tests.blood`).
    - Added `workspace_layer.ensure_preview_dirs` (`apps/workspace-layer/src/preview.blood`) and updated `sync_session_layered_scripts` (`runs.blood:775`) to preserve existing `preview/<session_id>/` files on mid-turn fallback cold restart, syncing `prev_head -> next_head` instead of wiping and re-syncing `.None -> next_head` (unit-tested in `preview_tests.blood`). Note: `retire_layered_attempt` (`run.blood:224`) still cleans up `preview/<attempt_id>/` once the attempt finishes.
    - Migrated `build_runtime.blood:70` from legacy `WorkerAccess(claim)` to `LayeredWorkerAccess(store_root.clone(), claim)`. Remaining legacy `worker-worktrees/` callers: `restricted_runtime.blood` (restricted Worker approvals + bash), `missions/specify/run.blood` (leader takeover), `missions/workspace_views.blood`, `Worktree`/`DraftRoot` trait requirements, and 8 legacy test files.
    - **Verification:** `bwrap_tests.blood` → `3/3`; `preview_tests.blood` → `2/2`; `run_cli_tests.blood` → `8/8`; `blood check . --all-errors` → `ok: check`; `sync_builtins.py --check` → `ok`; `plan_to_delivery.py --toolkits` → **passed**; `plan_to_delivery.py --agent-configuration` → **passed**; `./target/debug/sakti-iroh-spike apps/host-blood/target/libhost_blood.so` → passed.
    - **Live evals with deduped `sakti-run` (`cm=0` outer `sakti_codemode` wrappers in all traces):**
      - `verify_external_handoff`: `codex` Luna **2/2 (`1.0`, `1.0`)**, `verify_catches_external_mismatch` **`4/12`** tool calls *(down from `7/12` before dedup)*, `ext_codedb=true`; `pi` GLM **2/2 (`1.0`, `1.0`)**, **`8/12`** tool calls (`ext_codedb=false`, `ext_ws=true`).
      - `toolkit_codedb`: `pi` GLM **7/7** (`ext_codedb_non_git` `6/10`, `ext_codedb_multi_file_graph` `2/10`, `ext_codedb_parent_blocked` `1/6`, `ext_codedb_borrowing_parity` `2/10`, `codedb_skill_unprompted_load` `10` inner calls, `0` errs); `codex` Luna **6/7** (`ext_codedb_non_git` `2/10`, `ext_codedb_multi_file_graph` `1/10`, `ext_codedb_parent_blocked` `1/6`, `ext_codedb_borrowing_parity` `2/10`; `codedb_skill_unprompted_load` had 1/5 `invalid_request` from literal `\x08` backspace char in model `rg` string).
      - `skill_routing` (with `--skill-dir .agents/skills/blood-troubleshoot`): `plain_math_negative` **PASS** on both; `blood_sql_positive` made `0` tool calls on both (`skill_routing` has no `allowed_tools` / `--live-reads` configured).

- **Tools, layered workspace, prompt context, and external CodeDB (`8c860bed`..`ee5975c8`):**
  - `8c860bed` — renamed `sloppy_edit` to canonical `edit`, removed `find`/`grep` tools, wired read-only `bwrap` `bash` and overlay tools.
  - `de879990` — unified pinned `bash` on `workspace_layer.FrozenBase` (`pinned_frozen_base_path`), removed `SAKTI_BLOOD_LAYERED_WORKSPACE` gate and dead non-layered fallbacks, cleaned stale e2e test references (`plan_to_delivery.py`, `restricted_worker_acp.py`).
  - `7ffed904` — wired real read-only `bwrap` `bash` into `sandbox_tool_reply` in `run_cli/main.blood`, clarified relative `cwd`/path docs, fixed stale `leader_live_tests.blood` assertion.
  - `6ce9652d` — added `agents/prompt_context.blood` (`<env>`, `<available_references>`, keyed `<system-update>` deltas, active-grant tool guidance, GPT/Claude family overlays, narrow `repair_tool_call`), wired external RO `bash` via `external_bash_root`.
  - `cc826df2` — added optional `root?: string` across all 6 `codedb.*` tools with `external_workspace_scope` containment, non-Git `DirFd` `O_NOFOLLOW` recursive walk filtering secret/build/cache files (`cb_capture_external`), wired across all 6 roles (Build Workers, Captain/Explore, Specify Draft, Live Build/Completed Leader, Verify), updated Verify prompt notes and Leader→Verify handoff guidance (`missions/specify/prompt.blood`, `.agents/skills/specify/SKILL.md`).
  - `7095d86d` — wired real pinned `codedb` dispatch (`real_codedb_tool_reply`) into `sakti-run`.
  - `ee5975c8` — clamped `max_tokens` (`256..=8192`) and `max_results` (`1..=50`) in `codedb.blood`, returned `invalid_request` instead of `forbidden` when a directory is passed to file-only CodeDB tools, appended a 1-line built-in exclusions note on empty `codedb.context` results, blocked `.env`/`.env.*` (keeping `.env.example`/`.sample`/`.template`/`.dist`) in `Scan.read`, and added fallback-`rg`/CodeDB-snippet guidance in `prompt_context.blood`.
  - **Verification:**
    - `blood check --all-errors` → `ok: check`
    - `codedb_tests` + `scan_tests` + `prompt_context_tests` → `21/21` passed; `run_cli_tests` (real `codedb` binary) → `6/6` passed; `layered_workspace_tests` → `5/5` passed; `codedb_access_tests` → `7/7` passed
    - Live `sakti-evals` `toolkit_codedb` (`36c546b`, real `codedb` + cached Vue 3 repo + 2 minimal fixtures): `codex` `gpt-6-luna` `low` **6/6** (`139,804 in / 1,282 out / 76,892 cached`, 46.8s, 0 schema/parse errs); `pi` `wireloop/glm-5.3-flash` **6/6** (`22,431 in / 5,960 out / 26,496 cached`, 59.8s, 0 schema/parse/codemode errs).
  - **Note:** `sakti_eval_sdk` (`src/graders/trace.blood`) counts every `.ToolCallEvent` blindly; fixed at the `sakti-run` producer boundary above (`merge_codemode_events`).

- **SQL migration Wave 5.** Migrated 121 remaining test files to
  `sql` and `sql.sqlite`, retired the two legacy connection helpers, and
  removed the direct `bsqlite` dependency. The lockfile retains the same
  transitive revision through `sql.sqlite` with a scoped capability grant.
  `blood pkg lock` verified all four dependencies and
  `blood check --all-errors` passed. All 23 focused database, approval,
  Worker inbox, Specification lifecycle, and Assessment runtime tests
  passed. The rebuilt Blood shared library passed Iroh health and
  unknown-request smoke checks and headless Plan-to-Delivery with fake ACP,
  including Mission approval, Specify DAG, Build, Verify, Merge, replay,
  and restart. A follow-up removed the migration's added lint warnings
  by dropping redundant string clones and surfacing unexpected SQL
  failures in test helpers. Package-wide lint still exits nonzero with
  2,759 warnings. The pre-wave checkout had 2,773, and comparing warning
  messages by file shows no additions relative to that baseline. The
  package check and all 37 focused tests passed after the cleanup.

- **Harness follow-ups #2–#7 (Antigravity #1 skipped):**
  - `#7` (committed as `088c7490`): switched remaining live transport Code Mode schedulers (`multi_runtime.blood`, `missions/specify/run.blood`, and related transport/test callers) from hardcoded `providers.vibe.Vibe` / `Catalog.ManagedVibe` to `ManagedProviders` / `ManagedCatalog`. Passed `blood check --all-errors` and `111/111` focused Blood tests.
  - `#2` [installation.blood](../../apps/host-blood/src/harnesses/installation.blood) + [installation_tests.blood](../../apps/host-blood/src/harnesses/__test__/installation_tests.blood): implemented via OpenCode DeepSeek worker + integration owner (tightened Codex active receipt verification on disk: `npm_tree`, Linux target SHA-256, `codex-package.json`, `CODEX_BINARIES` ownership/mode/canonicality). Manual `std.Json` map encoding/decoding for `InstallLedger` and `std.crypto.sha512` + `std.enc.base64_str` SRI.
  - `#3` [credential_store.blood](../../apps/host-blood/src/harnesses/credential_store.blood) + [credential_store_tests.blood](../../apps/host-blood/src/harnesses/__test__/credential_store_tests.blood): 8-slot `SLOTS` table, descriptor-relative owner-private read/replace/delete (`O_NOFOLLOW`, `0o400`/`0o600`, `nlink == 1`, size `<= 16384`, atomic tmp write + fsync + rename), fixed-endpoint HTTPS probe specs, status mapping, SHA-256 evidence generation tracking, and `/v1/worker-credentials` route parsing.
  - `#4` [process_scope.blood](../../apps/host-blood/src/harnesses/process_scope.blood) + [process_scope_tests.blood](../../apps/host-blood/src/harnesses/__test__/process_scope_tests.blood): root-owned trusted systemd tool lookup, cgroup v2 syntax/path/membership/drain matching, D-Bus unit object-path escaping, `busctl` property parsers, `cgroup.events` populated parsing, scope receipt naming/scratch/binding validation, and `busctl` argv builders.
  - `#5` [workspace_recovery_leader.blood](../../apps/host-blood/src/transport/workspace_recovery_leader.blood), [workspace_recovery_captain.blood](../../apps/host-blood/src/transport/workspace_recovery_captain.blood), [workspace_recovery_roles.blood](../../apps/host-blood/src/transport/workspace_recovery_roles.blood) + [recovery_seal_authority_tests.blood](../../apps/host-blood/src/transport/__test__/recovery_seal_authority_tests.blood): replaced fail-closed stubs on `LeaderRecoveryAuthority.Local` / `LocalAt` and `CaptainRecoveryAuthority.Local` with real SQLite, Git (`PATH`-aware matching `missions/integration/git.blood`), workflow-skill, and inode checks that fail closed when tables/evidence are missing or tampered.
  - `#6` [worker_session.blood](../../apps/host-blood/src/harnesses/providers/vibe/worker_session.blood) + [vibe_worker_session_tests.blood](../../apps/host-blood/src/harnesses/providers/vibe/__test__/vibe_worker_session_tests.blood): non-nil UUID validation, snapshot path/size bounds, duplicate-key-rejecting `CURRENT`/`runtime-state.json` configuration checks, single-turn `sakti_codemode` settled-result verification, checkpoint validation, continuity marker handling, and account domain formatting while preserving Rust's empty `VIBE_WORKER_CONFORMANT_PINS = []`.
  - **Verification:**
    - `blood check --all-errors` → `ok: check`
    - `blood test host_blood -k 'managed providers' -k 'canonical approval wire' -k 'proposal revision route' -k 'proposal create route' -k 'Captain stages' -k 'codex' -k 'pi ' -k 'vibe' -k 'catalog '` → `111/111` passed
    - `blood test host_blood -k 'harness ' -k 'vibe worker' -k 'captain local authority' -k 'Leader recovery' -k 'Captain recovery'` → `18/18` passed
    - `blood test host_blood -k 'harness install'` (after Codex receipt hardening) → `3/3` passed
    - `blood test host_blood -k 'local seal authority'` → `2/2` passed
    - `blood build host_blood --emit cdylib --emit-header target/iroh_abi.h -o target/libhost_blood.so` → `ok`
    - `./target/debug/sakti-iroh-spike apps/host-blood/target/libhost_blood.so` → passed
    - `plan_to_delivery.py --agent-configuration` → passed
    - `plan_to_delivery.py --toolkits` → passed
    - `workspace_recovery_parity.py` → passed
    - `permission_preferences.py` → passed
  - **Remaining boundaries (by design):** Antigravity (`#1`) skipped per user decision; `VIBE_WORKER_CONFORMANT_PINS` stays empty matching Rust; online release download/extraction daemons (`reqwest`/`tar`/`flate2` HTTP client loop) and live `systemd-run`/`busctl` execution remain library-backed policy/validation modules.

- **Wave 4 — Shared harness lifecycle (`5d` & parent Checklist `5` closed, Antigravity skipped):**
  - Added under `apps/host-blood/src/harnesses/`:
    - [roles.blood](../../apps/host-blood/src/harnesses/roles.blood) (`harness_codemode_ready`, `harness_private_empty_dir`, `harness_runtime_stamp`).
    - [disk.blood](../../apps/host-blood/src/harnesses/disk.blood) (`harness_ensure_dir_private`, `harness_write_private`, `harness_read_bounded`).
    - [credentials.blood](../../apps/host-blood/src/harnesses/credentials.blood) (`CredentialAuthStatus`, `CredentialStatus`, `harness_credential_status`, strict single-key `harness_parse_private_key`).
    - [archive.blood](../../apps/host-blood/src/harnesses/archive.blood) (`harness_archive_sha`, `harness_archive_format_supported`, `harness_archive_entry_allowed`).
    - [launch.blood](../../apps/host-blood/src/harnesses/launch.blood) (`harness_executable`, `harness_trusted_candidates`, `harness_retry_remaining_ms`).
  - Added [shared_harness_tests.blood](../../apps/host-blood/src/harnesses/__test__/shared_harness_tests.blood).
  - **Verification:** `blood check --all-errors` → `ok: check`; `blood test -k "harness "` → `3/3` passed; `blood build host_blood --emit cdylib --emit-header target/iroh_abi.h -o target/libhost_blood.so` → `ok`; `./target/debug/sakti-iroh-spike apps/host-blood/target/libhost_blood.so` → passed.
  - **Note:** Optional online release downloads (`installation/mod.rs`), systemd scopes (`process/systemd.rs`), and legacy Rust Seal writers for `Leader`/`Captain` recovery remain outside this scope.

- **Wave 2b/3 Host wiring, rebuild & acceptance (`5b` & `5c` closed):**
  - Added `CODEX_APP_SERVER_ARGS`, `codex_app_server_args`, `codex_rpc_program` (`SAKTI_CODEX_BIN` or trusted `PATH`), `codex_option_key_valid`, and `layer Codex(cwd)` in [session.blood](../../apps/host-blood/src/harnesses/providers/codex/session.blood).
  - Wired Codex into [managed_adapter.blood](../../apps/host-blood/src/harnesses/providers/managed_adapter.blood) (`ManagedProviders` routing `pi`, `codex`, and `vibe` over separate mutexes; `ManagedCatalog` exposing `codex` with `reasoning_effort` while keeping `antigravity` unsupported) and [plan_wire.blood](../../apps/host-blood/src/transport/plan_wire.blood) (raw trace runtime id `"codex"`).
  - Extended [pi_adapter_tests.blood](../../apps/host-blood/src/harnesses/providers/pi/__test__/pi_adapter_tests.blood) to verify `codex` discovery, capabilities, validation, and routed fake-peer execution alongside `pi` and `vibe`.
  - **Verification:**
    - `blood check --all-errors` → `ok: check`
    - `blood test -k "managed providers"` → `1/1` passed
    - `blood test -k "codex"` → `10/10` passed
    - `blood test -k "catalog "` → `17/17` passed
    - `blood build host_blood --emit cdylib --emit-header target/iroh_abi.h -o target/libhost_blood.so` → `ok`
    - `./target/debug/sakti-iroh-spike apps/host-blood/target/libhost_blood.so` → passed
    - `plan_to_delivery.py --agent-configuration` → passed
    - `workspace_recovery_parity.py` → failed once transiently in chained run, passed on diagnostic and immediate reruns
    - `permission_preferences.py` → passed

- **Wave 2b — Codex `5b` live session adapter (worker: `opencode` `wireloop/deepseek-v4.1-flash-1214`):**
  - Brief: [briefs/codex/live.md](briefs/codex/live.md).
  - Implemented [session.blood](../../apps/host-blood/src/harnesses/providers/codex/session.blood) (`codex_adapter_resolve`, `codex_idle_notice_ok`, `codex_adapter_start`, `codex_adapter_next`, `codex_adapter_close`, `Codex.WithProgram`). Integration fix: reordered `st.child = .Some(move child)` before consuming `old` in `cdx_sess_install_child`.
  - Integration-owner test: [codex_session_tests.blood](../../apps/host-blood/src/harnesses/providers/codex/__test__/codex_session_tests.blood).
  - **Verification:** `blood check --all-errors` → `ok: check`; `blood test -k "codex"` → `10/10` passed.
  - **Still open for 5b:** Wire Codex into `ManagedProviders`/`ManagedCatalog` with executable discovery, rebuild `libhost_blood.so`, and run headless Iroh check.

- **Wave 3 — Vibe `5c` parity helpers (worker: `opencode` `wireloop/deepseek-v4.1-flash-1214`):**
  - Brief: [briefs/vibe/README.md](briefs/vibe/README.md).
  - Implemented (keeping `acp.blood` untouched):
    - [continuity.blood](../../apps/host-blood/src/harnesses/providers/vibe/continuity.blood): canonical UUID `vibe_continuity_valid_id`, delivery transitions, env/domain builders.
    - [plan.blood](../../apps/host-blood/src/harnesses/providers/vibe/plan.blood): `vibe_plan_identity`, `vibe_plan_snapshot_path_valid` (exact `allowed_file` allowlist), `vibe_plan_snapshot_size_ok`.
    - [codedb.blood](../../apps/host-blood/src/harnesses/providers/vibe/codedb.blood): `vibe_codedb_registration_json`, `VIBE_CODEDB_TOOLS`, `vibe_codedb_guided`, closed `vibe_codedb_version_supported`.
    - [command.blood](../../apps/host-blood/src/harnesses/providers/vibe/command.blood): `vibe_command_descriptor_valid`, `vibe_command_request_valid` (strict closed schema + duplicate-key rejection), `vibe_command_socket_path_fits`; tightened `VIBE_COMMAND_MAX_REQUEST_BYTES` to `16 * 1024` matching Rust `terminal::REQUEST`.
  - Integration-owner test: [vibe_parity_tests.blood](../../apps/host-blood/src/harnesses/providers/vibe/__test__/vibe_parity_tests.blood).
  - **Verification:** `blood check --all-errors` → `ok: check`; `blood test -k "vibe"` → `36/36` passed.
  - **Still open for 5c:** Wire helpers into live `worker_session` / `acp.blood` flows as needed.

- **Wave 2 — Codex `5b` pure modules (worker: `opencode` `wireloop/deepseek-v4.1-flash-1214`):**
  - Brief: [briefs/codex/README.md](briefs/codex/README.md).
  - Implemented and reviewed:
    - [release.blood](../../apps/host-blood/src/harnesses/providers/codex/release.blood): asset table, SHA-256 verification, manifest validation, archive entry bounds (integration fix: allow single trailing `/` for directories only), and preflight version check.
    - [plan.blood](../../apps/host-blood/src/harnesses/providers/codex/plan.blood): `codex_rollout_valid`, `codex_rollout_continuity_valid` with recursive duplicate-key rejection, `codex_binding_domain`, `codex_role_allows_replacement`.
    - [transport.blood](../../apps/host-blood/src/harnesses/providers/codex/transport.blood): `codex_classify_frame` (strict envelope + duplicate-key rejection), `codex_deny_response_json`, `codex_map_rpc_error_code`, `codex_resume_error_reason`.
    - [turn.blood](../../apps/host-blood/src/harnesses/providers/codex/turn.blood): `codex_turn_failure`, `codex_retry_counts`, `codex_allowed_item_type`.
    - [client.blood](../../apps/host-blood/src/harnesses/providers/codex/client.blood): `codex_owner_matches`, `codex_owner_update_ok`, `codex_verify_sakti_codemode_inventory`, `codex_admit_codemode_item`, `CodexPolicy`.
  - Integration-owner test: [codex_tests.blood](../../apps/host-blood/src/harnesses/providers/codex/__test__/codex_tests.blood).
  - **Verification:** `blood check --all-errors` → `ok: check` (first try); `blood test -k "codex"` → `8/8` passed.
  - **Still open for 5b:** Live app-server subprocess/IO loop (`mod.rs`), `ManagedProviders`/`ManagedCatalog` wiring, and fake-peer tests porting `apps/host/src/harnesses/providers/codex/client/tests.rs`.

- **Wave 0 + Wave 1 (Pi native RPC module, Antigravity skipped):**
  - Split [MAP.md](MAP.md) Checklist 5 into `5a` (Pi), `5b` (Codex),
    `5c` (Vibe parity), and `5d` (shared harness lifecycle), noting
    Antigravity is skipped.
  - **Shared allowlist (`native_tools.blood`):** Ported
    [native_tools.rs](../../apps/host/src/harnesses/providers/native_tools.rs)
    and `native_tools.json` to
    [native_tools.blood](../../apps/host-blood/src/harnesses/providers/native_tools.blood)
    with grammar/overlap/duplicate/limit validation and `BuildWorker`
    exclusion. Added
    [native_tools_tests.blood](../../apps/host-blood/src/harnesses/providers/__test__/native_tools_tests.blood).
  - **Native Pi harness (`pi/{config,wire,mod,session}.blood`):**
    - Exposed reusable profile/JSON helpers in
      [profile_identity.blood](../../apps/host-blood/src/harnesses/providers/pi/profile_identity.blood)
      within the namespace.
    - Added [config.blood](../../apps/host-blood/src/harnesses/providers/pi/config.blood)
      (`pi_configured_model`, exclusive `0o600` `models.json` writer,
      `pi_config_inventory`).
    - Extended [wire.blood](../../apps/host-blood/src/harnesses/providers/pi/wire.blood)
      with `pi_upstream_status`, `pi_classify_error_message`,
      `pi_diagnostic_text` (redaction + 1024-byte UTF-8 clipping),
      `pi_error_detail`, `pi_retry_started`/`pi_retry_recovered`, and
      frame-bounded command encoding.
    - Added [mod.blood](../../apps/host-blood/src/harnesses/providers/pi/mod.blood)
      (`pi_has_project_marker`, `pi_validate_checkpoint_history`,
      `pi_prepare_private_launch` with cleared env and `0o700`/`0o600`
      private dirs/files, `pi_same_profile`, `pi_rpc_program`,
      `pi_attach_system_prompt`, `pi_read_checkpoint`, `pi_cleanup_guard`).
    - Added [session.blood](../../apps/host-blood/src/harnesses/providers/pi/session.blood)
      (`pi_native_prompt`, compaction progress/occupancy,
      `pi_onboarding_checkpoint_advanced`, `pi_codemode_launch_args`,
      `pi_no_tools_launch_args`, `pi_parse_descriptor`, `pi_probe_models`,
      and `pi_run_session` with fresh session, pinned continuation,
      native retry recovery, linear child reaping, and observed
      `stopped_before_offer` boundary).
    - Added
      [pi_config_tests.blood](../../apps/host-blood/src/harnesses/providers/pi/__test__/pi_config_tests.blood),
      [pi_wire_tests.blood](../../apps/host-blood/src/harnesses/providers/pi/__test__/pi_wire_tests.blood),
      and
      [pi_session_tests.blood](../../apps/host-blood/src/harnesses/providers/pi/__test__/pi_session_tests.blood)
      (using a disposable Python fake Pi peer reading mode from a sidecar
      file so the cleared child env stays strict).
  - **Verification:** `blood check --all-errors` → `ok: check`;
    `blood test -k "native tools"` → `3/3` passed;
    `blood test -k "pi "` → `42/44` passed on first run, then after moving
    fake-peer mode to a sidecar file and forwarding host `PATH` into
    `Env.Test`, `blood test -k "pi fake peer"` → `2/2` passed (44/44 Pi
    tests verified across both runs).
  - **Host wiring (`pi/adapter.blood`, `managed_adapter.blood`, live routes):**
    - Added [adapter.blood](../../apps/host-blood/src/harnesses/providers/pi/adapter.blood)
      (`Pi(root, cwd)` and `Pi.WithProgram(executable, root, cwd)`
      implementing `host_blood.agents.Adapter` + `AcpReply` with streaming
      `TextDelta`, single-run guard, native retry recovery, auth/timeout
      error mapping, and linear child reaping).
    - Exposed thin `pub` state wrappers (`VibeState`, `vibe_adapter_*`) in
      [acp.blood](../../apps/host-blood/src/harnesses/providers/vibe/acp.blood)
      without changing existing Vibe logic.
    - Added [managed_adapter.blood](../../apps/host-blood/src/harnesses/providers/managed_adapter.blood)
      (`ManagedProviders` routing `pi` vs `vibe` over separate mutexes,
      and `ManagedCatalog` exposing `pi` models/capabilities alongside
      `vibe` while keeping `codex`/`antigravity` unsupported and
      `Catalog.ManagedVibe` unchanged).
    - Wired `ManagedCatalog` / `ManagedProviders` into
      [agent_admission.blood](../../apps/host-blood/src/transport/agent_admission.blood),
      [plan_wire.blood](../../apps/host-blood/src/transport/plan_wire.blood)
      (also setting raw trace runtime id to `"pi"` vs `"vibe"`),
      [onboarding_wire.blood](../../apps/host-blood/src/transport/onboarding_wire.blood),
      and
      [workspace_recovery_roles.blood](../../apps/host-blood/src/transport/workspace_recovery_roles.blood).
    - Added
      [pi_adapter_tests.blood](../../apps/host-blood/src/harnesses/providers/pi/__test__/pi_adapter_tests.blood).
    - **Verification:** `blood check --all-errors` → `ok: check`;
      `blood test -k "pi adapter"` → `1/1`;
      `blood test -k "managed providers"` → `1/1`;
      `blood test -k "catalog "` → `17/17`;
      `blood test -k "pi witness"` → `6/6`;
      `blood test -k "vibe"` → `32/32`.
  - **Code Mode `lifecycle.mjs` bridge, Assessment successor launch, rebuild & Iroh acceptance (`5a` closed):**
    - Added [lifecycle_socket.c](../../apps/host-blood/src/harnesses/providers/pi/lifecycle_socket.c)
      (`sakti_pi_lifecycle_{listen,accept,read,write,close,unlink}`, `0o600`
      non-blocking `AF_UNIX` stream socket helpers) and registered it in
      [package.blood](../../apps/host-blood/package.blood).
    - Added [codemode_bridge.blood](../../apps/host-blood/src/harnesses/providers/pi/codemode_bridge.blood)
      embedding `lifecycle.mjs` (`0o600`), binding `<guard_dir>/lifecycle.sock`
      with a short `0o700` `/tmp/sp-<id>/s.sock` fallback when the path
      exceeds Linux's 108-byte `sun_path` limit, handling JSON-RPC 2.0
      `initialize`, `tools/list` (singleton `sakti_codemode`), `_sakti/ready`,
      and `tools/call` (strictly when armed & ready, refusing other tools
      with `-32010`), and running `pi_run_codemode_session` with
      `pi_admit_codemode_event` enforcement and post-arming
      `stopped_before_offer` suppression.
    - Added [pi_codemode_bridge_tests.blood](../../apps/host-blood/src/harnesses/providers/pi/__test__/pi_codemode_bridge_tests.blood)
      exercising happy-path `sakti_codemode`, disallowed RPC refusal
      (`-32010`), and disallowed native tool event (`PolicyUnsupported`).
    - Added `launch_assessment_pi_successor` in
      [workspace_recovery_roles.blood](../../apps/host-blood/src/transport/workspace_recovery_roles.blood)
      and flipped `pi_native_launcher_available()` to `true` in
      [witness.blood](../../apps/host-blood/src/harnesses/providers/pi/witness.blood),
      updating the three placeholder assertions in
      `pi_witness_tests.blood`, `workspace_recovery_assessment_tests.blood`,
      and `workspace_recovery_captain_tests.blood`.
    - **Verification:**
      - `blood check --all-errors` → `ok: check`
      - `blood test -k "pi "` → `47/47` passed
      - `blood test -k "assessment"` → `52/52` passed
      - `blood test -k "captain local authority"` → `1/1` passed
      - `blood build host_blood --emit cdylib --emit-header target/iroh_abi.h -o target/libhost_blood.so` → `ok`
      - `./target/debug/sakti-iroh-spike apps/host-blood/target/libhost_blood.so` → passed
      - `plan_to_delivery.py --agent-configuration` → passed
      - `workspace_recovery_parity.py` → passed
      - `permission_preferences.py` → passed
    - **Remaining outside 5a:** `LeaderRecoveryAuthority.Local`
      (`clean_mounts`, `current_authority`) and
      `CaptainRecoveryAuthority.Local` (`registry_revision`,
      `inputs_current`) remain fail-closed until their legacy Rust Seal
      writers are ported.

- Checklists 1–3 in [MAP.md](MAP.md) are now checked for the Blood Host
  and Vibe ACP scope (native Pi continuation remains tracked under
  checklist **5. Native provider harnesses**):
  - **Graph Max freeze:** Added `check_approved_hashed` in
    [check.blood](../../apps/host-blood/src/missions/verify/check.blood)
    so [freeze.blood](../../apps/host-blood/src/missions/build/freeze.blood)
    records the real SHA-256 of executed check output in `output_sha256`.
    Added [freeze_tests.blood](../../apps/host-blood/src/missions/build/__test__/freeze_tests.blood)
    covering `contract_freeze_pending`, out-of-scope refusal, branch move,
    clean worktree, replay, and `checked_freeze_receipts` against real Git
    and Bubblewrap.
  - **Initial Verify dispatch:** Added
    [initial_run.blood](../../apps/host-blood/src/missions/verify/initial_run.blood),
    wired it into
    [verify_follow_scheduler.blood](../../apps/host-blood/src/transport/verify_follow_scheduler.blood),
    and extended `recover_verify_follow_ups` in
    [follow_up_store.blood](../../apps/host-blood/src/missions/verify/follow_up_store.blood)
    for queued/running initial Vibe reviews. Added
    [initial_run_tests.blood](../../apps/host-blood/src/missions/verify/__test__/initial_run_tests.blood)
    covering check pass, check-fail short-circuit without launching the
    provider, `verify_check_receipts`, rework queueing, and restart
    recovery.
  - **Raw context traces:** Added `open_raw_trace`, `record_raw_prompt`,
    `record_raw_update`, `record_raw_reply`, and `close_raw_trace` to
    Captain (`plan_wire.blood`), Onboarding (`onboarding_wire.blood`), and
    Subagents (`subagents/dispatch.blood`).
  - **SQLite contention & approval restart fixes:** Added
    `open_bsqlite_retry` (retrying `bsqlite.Error.Busy` on open with a 1s
    pager busy timeout) in
    [results.blood](../../apps/host-blood/src/missions/integration/results.blood)
    and adopted it across `projects/store.blood`, `plan/sqlite.blood`,
    `conversations/context_capture.blood`,
    `missions/specify/{sqlite,controls,orchestration_store,plain_save}.blood`,
    `missions/build/{sqlite,preparation}.blood`, `missions/verify/chat.blood`,
    and `missions/work_slices/multi_scheduler.blood`. Added 1s busy timeouts
    to `skills/delivery.blood`, `skills/workflow.blood`, and
    `projects/workspace_views.blood`. Fixed `interrupt_durable_runs` in
    [durable_runs.blood](../../apps/host-blood/src/toolkits/codemode/durable_runs.blood)
    to preserve `paused_line` on inherited pending approvals. Fixed stale
    expectations in `plan_to_delivery.py` (restricted `verify.count` seed),
    `multi_delivery.py` (`saktiTools` Verify turn handling), and
    `projects_parity.py` (draining Worker `text_delta` before
    `turn_finished`).
  - **Verification:** Rebuilt `apps/host-blood/target/libhost_blood.so`,
    `target/debug/sakti-iroh-spike`, `target/debug/sakti-host`, and
    `target/debug/sakti-codemode-helper` (Forge `--jobs 2`). Passed:
    - `blood check --all-errors` and all targeted suites (7 raw-trace /
      freeze / initial-Verify / rework tests, 11 store regression tests,
      29 Worker chat / park-wake / Merge repair / inherited adoption tests).
    - Loopback Iroh smoke check.
    - All 8 `plan_to_delivery.py` modes (`default`, `--toolkits`,
      `--recovery`, `--lifecycle`, `--restricted`, `--restricted-single`,
      `--leader-takeover`, `--agent-configuration`).
    - All 19 standalone Iroh suites: `projects_parity.py` (default,
      `--onboarding`, `--native-check`), `workspace_parity.py`,
      `multi_delivery.py`, `project_clone.py`, `plan_exploration.py`,
      `skills_catalog.py --managed`, `toolkit_approvals.py`,
      `toolkit_artifacts.py`, `worker_recovery_live_e2e.py`,
      `workspace_recovery_parity.py`, `legacy_integration_retry.py`,
      `mission_commands.py`, `mission_explore_reports.py`,
      `mission_leader_approval.py`, `specification_save.py`,
      `permission_preferences.py`, and `host_inspection.py` (including
      `cutover_fixture.py` Rust snapshot creation).
- Leader rework queueing, claim sync, and settlement are now wired in
  [rework_settlement.blood](../../apps/host-blood/src/missions/specify/rework_settlement.blood).
  The Specify tick queues eligible `verify_runs` (`kind='leader'`,
  `state='queued'`) reusing `run_id` as `turn_id` with normalized Vibe
  selection matching in `leader_rework_current`, and `Store.claim`
  advances `verify_runs` to `running`. Terminal settlement (`Store.finish`,
  `Store.recover`, `cancel_turn`) atomically publishes accepted rework
  graphs to `lifecycle_rework` (omitting `worker` when unset for Rust
  compatibility), `verify_rounds` (with normalized findings/check
  receipts and sorted objectives), and `blood_multi_slices` /
  `blood_multi_builds`, enforces `verify_no_progress`, `verify_budget`,
  `verify_worker_integrated`, and `verify_invalid_graph`, settles
  `scope_change_required` and `verify_evidence_required`, and cleans up
  staged rows on interruption. Fixed an ambiguous `USING(build_id,mission_id)`
  join in `work_slice_propose_rework`, `work_slice_report_scope_hold`, and
  `verify_request_evidence` that returned `leader_state_unavailable` under
  `bsqlite`. `blood check --all-errors` and all 5 rework, launch
  settlement, kickoff, and sequential checklist tests passed.
- Rebuilt the integrated Blood Host and passed the loopback Iroh
  Plan-to-delivery scenario with fake ACP, including Plan, approval,
  Specification, Build, Verify, Merge, replay and restart. The separate
  Toolkit scenario exposed an outdated fixture that supplied a project
  executable as `npm`. The fixture now uses the pinned Nix npm, verifies a
  file written inside the scoped worktree, and checks the durable stop
  receipt. The existing probe still returned `launch_failed` with the
  pinned npm. The current probe passed the Forge stale-directory and
  private-HOME sandbox tests. With the rebuilt probe, the Toolkit run
  reached Verify after all three Worker slices integrated. Verify returned
  `harness_failed` on the text-only attempt, where the fixture expects
  `invalid_response` and no verdict receipt. The saved Verify prompt was
  8,297 bytes, exceeding Vibe's 8,192-byte turn input limit even though it
  fit the encoded ACP prompt budget. The adapter now checks the encoded
  256 KiB budget before spawning the provider. The inherited cutover
  fixture failed earlier in the Rust reference Plan turn with
  `harness_failed` and still needs acceptance.
- Sequential launch validates the ordered approved checklist, rejects an
  added, missing, or downgraded item, and saves the approved titles even
  when the Leader provides alternatives. The checkout check and all three
  launch settlement and kickoff tests passed.
- The next Toolkit run confirmed the scoped script wrote its proof file
  and persisted a stopped receipt. The dependent Worker then reached an
  open inbox row and failed with `store_unavailable` before its provider
  prompt. Opening the Graph Worker inbox and taking parked history now
  share a writer transaction. The replay test checks that the newly
  admitted generation receives its history once. The checkout check and
  all 29 Worker inbox, launch, and Vibe module tests passed.
- The next headless run recorded a successful Specification Code Mode
  reply and then failed before publishing the first text delta. Specify
  text and terminal writers now use the shared SQLite opener with a busy
  timeout. The runner distinguishes a stale attempt and a store failure
  while persisting text. The subsequent Toolkit and Plan-to-delivery Iroh
  replay run passed (`/tmp/sakti-toolkit-replay.log`).
- Foreground Leader and Specify capture now records provider replies and
  closes the raw trace on success or interruption. Worker capture records
  delivered replies and closes interrupted traces without waiting for
  restart. The new raw trace test covers reply redaction and a single gap
  on repeated close. The full checkout check, 8 context, chat and launch
  tests, and a follow-up run of 6 context and chat tests passed.
- Ready inherited Builds can now queue their first Graph Leader turn in
  the production Specify tick. Reservation, turn, grant and activity
  share one transaction. A Rust planning reservation with no turn keeps
  its operation ID. The graph turn reads the saved Specification and, if
  present, the approved orchestration mode through `orchestration.status`.
  The full checkout check and 13 launch, Leader and handoff module tests
  passed, including refusal to stage after the turn is marked cancelled.
  Integrated headless execution remains open.
- Ready inherited launch graphs now enter the Worker scheduler from
  the saved slice declarations. Adoption preserves dependencies, references,
  the per-slice Worker selection and handoff, and the approved Verify
  selection. The full checkout check and 18 handoff and scheduler tests
  passed. The fixture verifies one adoption, held-lifecycle refusal, a
  claim for the first eligible slice, and stable Git refs.
- Parent took over MAP 1 after the worker handed off Leader control,
  adjustment and freeze. The Graph scheduler now advances pending
  adjustments and skips fenced slices. The full checkout passed
  `blood check --all-errors` and all 17 Graph scheduler and live Leader
  tests. Leader launch now settles the staged graph, handoffs, and turn
  operation in one transaction. Failed, cancelled, and interrupted turns
  retire their planning generation. The full checkout check and 16
  Specification settlement and control tests passed, including one graph
  publication on terminal replay and discard on recovery. Ready graph
  admission is covered by the separate scheduler fixture above. Rework
  settlement, native Graph Max freeze, and headless acceptance remain open.
- MAP 3 now has a Blood-native Graph Merge repair draft using frozen
  review pins, Project-scoped conflict steps, and the existing Assessment
  scheduler. The inherited Build pump also consumes Rust authorizations
  that are still preparing. The parent fixed Blood compiler errors and
  added a disposable Git fixture for worktree preparation and replay.
  `blood check --all-errors` and all 17 Build preview, preparation,
  and Merge Assessment tests passed in the MAP 3 snapshot. Live Graph
  repair acceptance and downstream execution of a newly ready inherited
  Build remain open.
- MAP 2 recovery integration now includes the worker's inherited Build
  adoption, provider context capture, and parked Graph Worker inbox draft.
  The parent fixed the queue check at the idle boundary, reused one wake
  for messages queued before the next claim, and made Finish drain that
  queue. The inherited attempt only wakes automatically from the
  prepared state. Previously offered attempts remain interrupted until
  continuation evidence is available. `blood check --all-errors` passed
  in the MAP 2 snapshot. The shared tree check hit parse errors in the
  concurrent MAP 1 and 3 changes. All 10 Worker inbox, lifecycle
  handoff, and context capture module tests passed in the snapshot.
  Inherited attempt chat, Assessment continuation, and initial Verify and
  Leader rework dispatch still require implementation or acceptance.
- Specification preview diagnostics now distinguish a missing check,
  unavailable pinned script, multi-Project Mission, and missing or stale
  worktree snapshot. Valid plans can still be staged with a Max blocker.
  The draft returns structured coverage errors and corrective actions.
  The package check and 16 Specification and Build preview tests passed.
  The headless submission read returns null before publication, shows a
  Max blocker on the current preview, and preserves the inherited
  approved mode. All 10 lifecycle and discovery tests passed in the
  follow-up run. The public Iroh route still needs integrated acceptance.
- Specification stages Seq, DAG, and Max orchestration previews against
  the turn's saved revision. It validates Project assignments, dependency
  order, Verify and Contract Freeze ancestry, and one assignment per
  deliverable per mode. Blood publishes the Rust-shaped submission after a
  successful turn and discards the staged preview on failure or recovery.
  `blood check --all-errors` and all 11 Specification orchestration and
  lifecycle tests passed. A separate run passed all 7 declaration and
  live Leader regression tests. Discovery through live ACP remains for
  the final headless run.
- Specification now exposes provider discovery and Mission-scoped Worker
  observation and refuses retired draft turns. The shared provider list
  reads saved disablement, hidden models and custom models, and bounds large
  offsets. The package check passed. Provider settings, Worker observation
  and Onboarding suites passed, followed by a clean five-test Specification
  run with the direct discovery and stale-turn assertions.
- Pre-Build Specification now exposes the six CodeDB operations when a
  scanner is configured. The dispatcher binds the query to the current
  draft and rechecks authority before returning. Package check and 20
  focused Specification and Leader tests passed. The new assertions cover
  a missing scanner, a read-only draft grant, foreign Project refusal and
  phase retirement. A fresh real scanner run remains for headless acceptance.
- Verify and the local skills API now share Rust's absolute HOME and
  XDG_CONFIG_HOME search rules. Verify uses the selected Registry revision
  for Markdown and supporting files, and rechecks revision and enablement
  before and after each read. Disposable fixtures cover source and disk
  mirror changes, legacy and local skills, and an absolute XDG directory
  without HOME. Package check and 21 install, Verify reader, workflow,
  and skills wire tests passed. Live Project inventory still needs
  headless acceptance.
- Pre-Build Specification now dispatches canonical mutations, legacy
  workspace mutations, and Bash through the active draft grant. It
  checks the saved Mission permission mode, draft identity and turn
  phase after the decision, and settles approval leases with the script.
  The package check and 21 focused Leader admission and mount tests
  passed. The fixture verifies an approved write and structured edit,
  denial without effects, refusal after a mode or phase change, and
  the pinned cwd on a denied Bash request. Live Iroh acceptance remains open.
- Live Build Leader uses one approval lease per tool call. Two different
  worktree targets in the same script can each request and reuse exact
  consent. Script settlement interrupts all its pending approvals without
  touching a sibling script. A fresh read of the pending card preserves
  its session approval option.
- Build Leader now exposes Bash through the existing confined runner. It
  lists pinned virtual working directories when the request is ambiguous,
  keeps the exact directory identity through approval, and uses the durable
  output spool. The fixture runs Bash in a disposable Mission worktree
  alongside a takeover, confirms the mutation stayed in the selected
  worktree, and reads the saved output without another approval. Package
  check and 35 Leader, Bash, approval and lifecycle module tests passed.
  Pre-Build Specification Bash and integrated Iroh acceptance remain open.
- ACP Code Mode scopes session consent to the Host binding and validated
  provider session together. A fresh Vibe run cannot inherit a grant by
  echoing a previous session string. SQLite checks the live lease and running
  script before reusing exact-action consent. Onboarding Bash approval uses
  the pinned Project and directory identities, shows the command and optional
  filter, and skips approval for read-only saved output. Package check and 37
  bridge, admission and Onboarding tests passed. Another 18 admission and
  Leader tests passed after adding cross-script reuse and retired-script
  refusal.
- Specification and completed Leader now declare and dispatch the four
  canonical workspace scans. Specification binds its active draft and refuses
  a cancelled or phase-stale turn. Completed Leader uses the same saved Git
  tree as its existing read-only evidence tools. External scans share the
  protected path policy and recheck the current phase. Package check passed.
  The 13 Leader, external scan, and pinned scan tests passed. The subsequent
  five-test Leader run also covered anchored and raw reads from a live
  Specification draft, foreign Project refusal, and cancellation. Build
  Leader now resolves registered Project names within Mission membership
  and retains the separate scope checks for synthetic takeover selectors.
- Host startup now closes inherited raw conversation traces and writes the
  Rust-compatible interruption gap once. The 17 focused context and scan tests
  passed. The raw fixture preserves closed traces and the sequence cap. Live
  provider raw capture remains open.
- Lifecycle audit found that Graph Verify drops the pinned Project inputs on a
  combination conflict, preventing the inherited Merge Assessment workflow
  from claiming it. Rust retains the Mission diff and reviewed target and
  Mission pins so Merge can record the conflict. Also, Build retry currently
  commits the request and moves the saved Build to `preparing`, with no Blood
  production consumer for inherited preparation. Both remain tracked in MAP 3.
- The 42 focused Graph scheduler, Verify, Merge journal, and workspace recovery
  tests passed against the shared checkout. The recovery group covered
  Onboarding, Captain, Leader, and subagent fixtures. This verifies the current
  module contracts. Native continuation, live raw capture, and the open
  Graph Merge and Build preparation paths still need implementation.
- The 29 approval admission, session grant, composer permissions, and skill
  registry, install, and workflow tests passed. Headless acceptance still
  needs the live reconnect, interruption, mode switch, and Project inventory
  cases.
- The final package check and 31 context, Leader admission, external scan,
  and pinned scan tests passed after adding registered-name selection.
- Captain and Leader foreground Explore now install the external scanner
  from their prepared child grant before admission. The Host protects its
  data directory and registered checkout and Git common directories. The
  child still uses its pinned Project dispatcher for relative reads.
  Package check and 35 external scan, subagent dispatch, background Leader,
  and Onboarding wire tests passed. The focused fixture checks both parent
  roles, an undeclared sibling file, and refusal of external paths in
  background requests.
- Live Build Leader, Onboarding, and Captain use the common protected
  absolute-path scanner after checking their active role authority. The
  Leader test uses a live SQLite Build grant, reads a disposable external
  file, and refuses it once the turn becomes recovery-only. The package
  check and 24 external scan, Leader admission, and Onboarding wire tests
  passed. Captain and direct Onboarding external reads still need focused
  scenario coverage.
- Full Access and Restricted Graph Workers now dispatch absolute read, ls,
  find, and grep through the shared external scanner. The Host checks the
  active claim and protects registered checkout roots, Git common
  directories, Host data, and home credentials. Tests cover safe aliases,
  blocked aliases, a stale attempt, and relative Worktree dispatch.
  The package check and 33 Worker, workspace, and Explore tests passed.
- Restricted Worker now carries Code Mode source lines through guarded
  mutations, script management, and Bash to its permission store. The
  attempt and Mission permission listings expose the original paused line.
  Exact action replay on a different source line uses the same approval
  and leaves its original location intact. The package check and 25
  Restricted Worker dispatch, permission store, and Bash tests passed.
  The final Iroh scenarios still need to exercise this projection.
- Code Mode approval now carries the actual Psychoscript call site from the
  pinned VM through the helper protocol. The staged helper applies a local
  patch that uses the VM's existing source map. Build Leader and Onboarding
  put the source line on the approval ticket. The Host validates the line
  against the submitted script. Older helper frames can omit it. The package
  check, 43 focused Host tests, 13 VM tests, and the staged helper build
  passed. A real pipe exchange reported the same tool on lines 1 and 3.
  Restricted Worker permission continuation and final Iroh verification remain open.
- Onboarding foreground Explore uses the external paths in the same grant
  that is journaled for the child. Read, ls, find, and grep share the
  workspace scanner's limits and open external path components without
  following symlinks. Registry and home-directory changes invalidate the
  parent grant. The package check and 32 scan, dispatch, and Onboarding
  tests passed. The scan fixture checks protected children and symlink
  escapes; fake ACP reads a granted file through the production child
  dispatcher and a replay launches no second child.
- Explore subagent admission now requires a trusted HOME and an existing
  regular file or directory for each external grant. Protected roots are
  compared by their configured and canonical paths. The new module test
  exercises Onboarding-role admission with disposable paths and refuses
  both a missing root and access to the target of a credential-directory
  symlink. The package check and 23 dispatch and Onboarding wire tests passed.
  The later Onboarding dispatcher change connects these grants to scans.
- Onboarding `commit_existing_changes` stages a proposal from the active
  draft turn. The Mission and Project Iroh routes expose explicit confirmation
  and rejection. Confirmation stores one authorized candidate before taking
  Git locks, can recover an interrupted index publication, and repins the
  detached draft before recording completion. The package check and 44
  focused Onboarding review, storage, wire, and catalog tests passed.
  Real Git fixtures cover byte drift, refusal before the ACP turn completes,
  rejection without a commit, foreign locks, and replay after the ref moves.
  Integrated fake-ACP acceptance remains pending.
- The lifecycle handoff passed 48 focused proposal, approval, permission,
  Specification, Build, Graph Verify, and Merge journal tests. Verify
  retry now resolves historical review IDs within the Mission and checks
  the current Graph Build inside the writer transaction. The 13 repair,
  Graph Verify, and delivery routing tests passed after updating the wire
  fixture for the frozen-check digest column. The new regression covers
  foreign review refusal, exact replay, and stale review refusal.
  Blood-native Graph Merge repair still needs the Project-scoped
  Assessment flow from `/merge/repair`.
- Onboarding `onboarding.main_status` now preserves Git's porcelain status
  codes and counts each entry once. It checks the managed draft and running
  attempt, refuses nonempty arguments, and retains Rust's display bounds.
  The real Git fixture distinguishes an added-and-modified path from a
  modified tracked file. The package check and 29 Onboarding review and wire
  tests passed.
- Prepared ACP input is now recorded after a successful provider start in
  Captain, Onboarding, Plan Explore, Worker, Specify, Verify, Assessment,
  and subagent flows. Fresh managed Vibe calls add delivery metadata in
  the same transaction when the table is available. The acknowledged
  configured model and the `fallback_initial` / `started` projection are
  covered by a Graph Worker context test. `blood check --all-errors` and
  55 focused Plan, Graph Worker context and chat, Assessment, and Vibe
  tests passed. Raw events and native continuation delivery remain open.
- Verify chat and rework now inspect the saved Project Git pins before
  admitting fresh requests. They compare the saved review, worktree
  identities, seal, selection, and lifecycle version again before writing.
  A moved target disables transcript sending and refuses fresh chat and
  rework without writing a request. Exact chat replay still returns the
  saved message. The package check and 16 focused Verify authority, Git,
  Merge owner, and Assessment tests passed.
- The Lifecycle regression run passed 33 tests across the Specification
  reference, Build, proposal, permission, and Integration retry routes.
  The assertions cover immutable reference snapshots, explicit clearing,
  stale proposal revisions and approval pins, permission persistence, and
  exact Integration retry replay. A second group of 19 module tests
  passed for Specification controls, lifecycle, and Graph Verify,
  including inherited snapshots, rejection without writes when capture
  is missing, frozen check execution, and stale check refusal.
- A fresh inherited Merge approval now revalidates accepted repair proof
  under the saved Review and Build authority before publishing. The Git
  effect writes the target and its witness together. A recovering job only
  observes a stored effect and records its receipt, or parks when the
  effect was never applied. The package check and 28 focused Merge,
  integration Git, owner, and Assessment tests passed. The Git and fake ACP
  fixture covers exact approval replay and a restart between Git
  publication and the SQLite receipt, with one final receipt. Integrated
  headless acceptance remains pending. One additional Git test passed
  for exact Rust combined commit metadata, including refusal of an
  otherwise identical tree and parents with a different commit message.
- Fresh Merge repairs now claim a queued legacy operation once, rerun the
  exact pinned conflict, and drive the Assessment. The proof checks
  candidate parents, the reviewed Mission tree, the exact changed path
  list, and JSON tokens after stripping only insignificant whitespace.
  Settlement fences the same review, Build version, and Git receipts, and
  the inherited Merge read projection exposes the outcome and Assessment
  history. The package check and 31 focused Git, journal, owner, and
  Assessment tests passed. A disposable repository and fake ACP provider
  attest the candidate once with both refs intact before the next explicit
  Merge approval. Native Pi Assessment remains under MAP 5.
- Captain `mission.propose` validates Project scope, branch pins, and
  referenced Explore evidence before staging one decision. The successful
  turn and its decision commit together in `toolkit_plan_decisions`.
  Preparation delegates to the canonical proposal writer and reconciles a
  draft already committed when the preparation acknowledgment was lost. The package
  check and 19 Plan, Proposal, and Explore Report tests passed, including
  rollback before the decision commits and exact terminal replay refusal.
  The later combined run passed 28 tests. It covers a real Git Project
  through staging and the canonical draft writer, one draft across
  replay, and a durable `skipped` decision for a completed turn with no
  proposal.
- Unscoped Captain turns advertise `project.register`, `project.init`,
  and `project.clone`. Registration rechecks the turn inside its write
  transaction and returns the same ID for the same checkout. Init and
  clone return confirmation payloads. The package check and 23 Captain,
  Plan Store, and Code Mode discovery tests passed, including forbidden
  destinations, checkout aliases, stale turns, and preparation replay.
- Live Build Leader now advertises CodeDB when the Host configures its
  scanner. The grant resolves the current Build or takeover worktree under
  the same authority as workspace reads. The 16 Leader tests passed,
  including the read-only takeover mount and foreign-slice refusal.
- Merge repair startup now records the Rust `repair_interrupted` step and
  `merge_uncertain` lifecycle blocker under the saved review and Build
  version. All four Merge journal module tests passed, including replay
  leaving the version and operation count unchanged.
- Verify, Subagent, and Assessment now save prepared ACP user input.
  Verify uses the Single-Project review attempt ID or the Graph review ID.
  The 25 Verify tests include prompt capture under the attempt ID and
  exclusion of the private checkout. The 24 Subagent and Assessment
  tests include one durable Assessment input across request replay.
  Durable Code Mode and Assessment also attach dispatched tool calls to
  the latest captured input. The package check and 22 focused context,
  Verify, Assessment, and script journal tests passed. The Assessment
  fixture verifies its submission record survives exact replay. Tool
  capture outside those runtimes, delivery metadata, and raw writers
  remain open.
- Captain now exposes scoped Project list/open and pinned CodeDB using the
  immutable Plan Project commits. Restricted Workers use read-only Git and
  CodeDB mounts with the active attempt and Project fence. The package
  check and 10 Git and Restricted scan tests passed, including branch
  visibility and refusal of foreign scope.
- Graph Worker handoff now reads the adopted attempt's frozen Build
  specification, dependencies, and scoped references. The scheduler test
  checks handoff identity and reply paging after resume. The combined
  scheduler, permission dispatcher, and CodeDB suites passed 28 tests.
- Captain, Onboarding and Worker turn runners now record the prepared ACP
  input under the same journal contract as Leader. The package check and
  17 capture, Worker and Onboarding module tests passed. Startup also
  marks previously running context tool records interrupted. The three
  focused context and stream tests passed, including replay of recovery.

- Blood Worker replies now persist in the Build stream under the active
  attempt and generation. Graph Worker chat pages those saved replies.
  The scheduler test covers paging across resume, refuses a late delta
  from the previous generation, and refuses writes after completion.
  The package check and scheduler suite passed.
- Build Leader uses its live approval gate for canonical Workspace edits,
  and scan and anchored reads share a script-local snapshot store. The
  package check and all 12 Leader admission tests passed, including the
  canonical write denial. Onboarding validates canonical mutations before
  requesting consent and includes the normalized target paths.
- Psychoscript terminal frames now carry console output and source error
  line into durable script receipts. The prepared helper passed 12 tests
  and built, and the Host passed 47 focused Toolkit and permission tests.
  The pinned VM's synchronous tool callback does not expose a call-site
  line. Paused approval line capture remains open.
- Verify chat refuses an assigned follow-up if the saved review seal or
  reviewer changes, or the prior verdict is invalid for that review.
  Rework admission decodes the stored verdict instead of matching
  substrings. All seven focused Verify authority and verdict tests passed.
  Six Build admission tests passed. Build retry keeps the interrupted
  Build and journals the operation once.
  The combined Graph Build, Verify, Merge journal, and Build wire suites
  passed 38 tests.

- Assigned Vibe Verify follow-ups now run with the saved reviewer and review
  pins, journal their input and response, and reserve the next question in
  the same transaction that settles the current attempt. The gate stays in
  Verify while the inbox has questions. The fixture uses two questions and
  proves that a later pass preserves the first finding and queues Leader
  rework. An approved check requires the original matching passed receipt
  and is never run again for a follow-up. The test also verifies that
  restart retires queued and running legacy attempts with different
  dispatch dispositions, preserves a partial reply, and leaves a native
  attempt with its existing owner. A Markdown-only Specification save now explicitly tests that
  the captured reference bytes and metadata survive. `blood check
  --all-errors` and 19 focused Assessment runtime, Verify authority,
  Specification controls, and Specification references tests passed.
  Initial Verify, Leader rework dispatch, live activity, and native
  continuation remain open.

- Onboarding Code Mode exposes the foreground Explore subagent with a
  grant tied to the current draft, turn, Project, and deadline. A fake ACP
  fixture verifies replay with one launch, role discovery, draft read
  access, and refusal of writes, foreign Projects, and stale turns.
  Package check and 15 Onboarding and discovery tests passed. Explore
  external path grants and the Onboarding dirty-commit flow remain open.

- Rechecked nine proposal revision, canonical approval, Mission permission,
  and Explore attachment tests. The fixtures cover immutable revision evidence,
  stale proposal refusal, approval replay, persisted permission settings, and
  attachment replay after the original Explore attempt changes.

- Restricted Worker now grants canonical `script.manage` and routes it
  through the exact-action approval ledger in Ask for Approval and Accept
  Edits. The dispatcher revalidates the saved permission mode and active
  generation before using the assigned Project worktree. Package check and
  39 focused policy, dispatch, continuation, script, and Restricted scan
  tests passed. The seven discovery tests also passed, including the
  canonical schema and refusal outside the grant. Integrated Iroh replay
  remains open.

- Build Leader exposes `script.manage` during a live Build. It admits the
  exact request through the existing approval gate, rechecks the selected
  Mission worktree after discovery, and keeps Code Mode runs under the
  Mission conversation owner. Leader and Worker Code Mode now launch with
  bubblewrap, cleared environment, network isolation, and a descriptor-bound
  worktree. Package check and 35 focused Blood tests passed. Forge passed both
  native launcher tests, including the opt-in npm sandbox test. Scoped Git
  metadata still needs parity work.

- Restricted Worker settlement closes scripts for its exact attempt and
  generation after ACP closes. An unsuccessful live Build Leader turn
  closes its Code Mode conversation scripts. Cleanup uses the script
  mutation lease, persists terminal state, and preserves other owners.
  Package check and 28 script lifecycle, dispatcher, and Leader approval
  tests passed. Integrated cancellation over Iroh remains open.

- The canonical approval test now exercises a proposal with completed
  Explore evidence. It advances the worker to a second completed attempt
  before approval and verifies that the Mission inherits the original
  pin. It also deletes the pin to exercise transaction rollback, then
  verifies approval and exact replay after restoring the reviewed pin.
  All seven canonical approval, proposal revision, and Explore attachment
  tests passed.

- Blood-native Graph Worker chat now has a generation-fenced SQLite
  inbox and a Worker runner that takes queued messages in order at a clean
  provider boundary. The runner passes the original assignment and recent
  completed exchanges into the next ACP request. The fake adapter test
  verifies delivery and a persisted reply. Queue tests cover attempt
  fencing, sealed inboxes, replay, and ambiguous offers across restart.
  Package check and eight Worker tests passed.

- Full Access and Restricted Graph Worker runtimes now use the chat
  inbox. The Host send, Finish, and transcript functions route registered
  graph attempts to this journal. The module fixture exercises send and
  Finish during fake ACP, cursor-based message reads, linked reply
  generations, and retirement of uncertain offers on restart. Completion
  fences the enqueue boundary before sealing a Git checkpoint.
  Package check and 14 Worker chat, run, and coordination tests passed.
  The runtime currently waits for Finish after a follow-up using the
  Worker idle timeout. Rust-style parked idle turns and resumption, full
  context records, and integrated Iroh acceptance remain open.

- Graph Worker follow-up context now uses the Host-generated operation ID
  from queue admission through the provider grant and Code Mode tool
  receipts. The context reader projects the linked user message and
  reply, and the Worker operation index pages those follow-ups by reply
  generation. Package check and 23 focused context, Worker chat and ACP
  bridge tests passed. Raw adapter capture and instruction-delivery
  records remain open.

- Live Vibe-backed Leader turns now write their prepared ACP prompt blocks
  to the Rust-compatible context journal. The focused parity test checks
  the operation, purpose, timing, selection and exact prompt blocks, and
  confirms that the ACP tool binding is excluded. Package check and the
  new focused test passed. Recovery notices remain outside this capture.

- MAP 2 handoff adds Worker chat and handoff, Verify chat and rework, and
  conversation context and stream read routes. Integration connected
  Verify and Subagent subscriptions to the durable stream cursor.
  The combined Blood package check and 70 existing focused tests passed.
  The new cursor replay test passed after fixing its SQLite setup.
  Remaining roles and context records,
  Blood-native Worker message and handoff storage, Verify authority and
  Git-pin checks, and active Rust Worker adoption remain open. Native
  Pi continuation still depends on MAP 5.
- MAP 1 handoff adds ACP session identity plumbing for Leader approval
  reuse and extends the Onboarding, Captain, Leader, and Worker tool
  dispatchers. The combined package check passed. Remaining role
  operations and console and paused-line receipts are listed in MAP.

- Packaged Host bootstrap is complete at the module level. The launcher
  resolves the Rust Host data directory and default log path, emits
  structured lifecycle records, and keeps the development fixture
  invocation. Forge passed all 17 focused bootstrap tests, covering
  arguments, path resolution, NDJSON, data locks, migrations and reopen.
  The final integrated E2E will rerun packaged cutover and Rust restore.

- Specify activity now journals pending and resolved Build Leader approval
  events in the same transactions as the approval receipts. The package
  check, 39 focused tests, and shared library build passed. Leader
  takeover over Iroh read both pending and resolved events in order for
  Deny and Approve Once, exactly once per decision. Session-grant identity
  propagation remains open.

- Onboarding Code Mode reads the active managed draft through `read`,
  `ls`, `find`, and `grep`. The package check, nine Onboarding storage
  tests, shared library build, and Onboarding Iroh scenario passed. The
  fake ACP turn checked raw and anchored reads of draft-only content,
  listing, finding, grep, and rejection of a foreign Project.

- Assessment workspace recovery now checks the current Worker or Merge
  owner, pinned Pi witness, and private session directory through the
  public recovery dispatcher. The package check and 13 focused tests
  passed, including blocked receipts and replay. The rebuilt library
  passed the mixed-role Rust HTTP/Blood Iroh recovery regression.
  Native Pi Assessment continuation remains open and returns a blocked
  receipt without reserving a successor.

- Toolkit Iroh verifies the 48 KiB Verify evidence budget across separate
  scripts in one review turn. Pinned diffs consume the shared budget, a
  further large diff is refused, and a smaller diff still succeeds. The
  fake ACP fixture runs this case without a CodeDB scanner.

- Worker recovery has a standalone scheduler that starts after
  startup recovery and signals the Assessment cancellation service before
  joining the background thread. The package check, 55 focused dispatch
  and Assessment tests, Forge probe build, and both Legacy Integration
  Retry Iroh cases passed. The live Worker recovery fixture uses fake ACP
  and Psychoscript to publish advice from a frozen prompt in a private
  cwd. The public route returns the same ready advice after restart.
  The fixture verifies that the provider launched once. Workspace
  recovery of an interrupted Assessment remains open.

- Verify Code Mode exposes `skill.read` and `skill.list` behind the
  active review fence. The reader supports the enabled managed and local
  catalogs and checks file access and enablement around reads. The package
  check, eight focused reader and discovery tests, shared library build,
  and Toolkit Iroh with fake ACP passed. Iroh listed the enabled fixture
  skill and read its current revision while Workers used their pinned
  revision. Skill reads leave the verdict evidence prerequisite intact.

- The Mission conversation now exposes the Build Leader's pending Code
  Mode approval for the exact active turn. The lookup supports Blood's
  Mission-keyed scripts and inherited Rust conversation IDs. The package
  check, 22 focused tests, and shared library build passed. Leader
  takeover over Iroh reads approval IDs from the public conversation,
  submits Deny and Approve Once, and confirms the pending card is absent
  after completion. Approval events and session grants remain open.

- Single-Project Verify with Code Mode now uses the shared evidence filter,
  checks its own durable review and Git pins, and requires a submitted
  verdict. The Reylo migration adds an optional receipt and keeps the
  existing verdict projection for phase and repair logic. The 29 focused
  tests passed, including legacy rows and reset paths. The storage guard's
  four receipt tests passed after adding refusal of mismatched verdicts.
  Single-Project Iroh verifies the evidence prerequisite, duplicate
  refusal, pinned checks, and receipt replay after restart. Multi-Project
  Toolkit Iroh passed on the same library build.

- Worker recovery notice publication revalidates the exact claim and only
  stores canonical advice. The Iroh recovery read returns the saved state
  and advice without mutating the notice. The package check, 16 focused
  notice and advice tests, and library build passed. Both Legacy Integration
  Retry Iroh cases read the startup-parked Rust notice, refuse a foreign
  attempt, and read the same response after restart. Live advisory launch
  and Assessment scheduler integration remain open.

- Build Leader live Code Mode writes now bind approval to the durable
  script, exact action and pinned Worktree. The decision route revalidates
  the lease and applies mode switches transactionally. The package check,
  library build, and 28 authority, admission, wire and Worker dispatch
  tests passed. Fake ACP Leader takeover over Iroh verifies Deny and
  Approve Once before checkpointing and integrating the approved change.
  The fixture reads the pending approval ID from disposable SQLite.
  Public approval card delivery and ACP session grants remain open.

- Multi-Project Verify applies the Rust core evidence filter to candidate
  `read`, `ls`, `find`, `grep`, and optional CodeDB replies before returning
  them to the script. Successful pinned evidence unlocks
  `verify.submit_verdict`. The per-turn 48 KiB budget covers CodeDB text
  and pinned Git evidence. The package check, six core and Git evidence
  tests, library build, and fake ACP Toolkit Iroh with and without the
  Nix-pinned CodeDB scanner passed.
  Iroh refuses a zero-page `ls`, keeps the verdict locked after that
  refusal, and then accepts it after a pinned `read` before any Git evidence.
  Single-Project dispatch and live budget exhaustion remain open.

- Worker recovery notice scan, claim and parking passed the package check
  and all seven focused tests. Host startup now parks abandoned dispatches.
  The shared library build and both Legacy Integration Retry Iroh
  scenarios passed, checking the abandoned notice and the original Git
  publication and replay. Scheduler wiring and provider launch remain open.

- Multi-Project Verify with Code Mode now requires one valid verdict
  receipt after pinned Git evidence. The existing review write persists
  the full receipt, including the summary and scoped finding evidence.
  Sixteen focused tests, the package check and the library build passed.
  The Toolkit Iroh fixture rejects text-only output, requires evidence,
  refuses a duplicate, and reopens the original receipt after restart.
  Leader takeover passed with a Code Mode verdict. Lifecycle passed after
  its editor fixture adopted the canonical save request. It checks the
  saved finding, the fresh passing receipt after repair, and Merge.
  Legacy text reviews, Single-Project Verify and other evidence tool
  prerequisites remain open.

- Multi-Project Verify now discovers and calls `verify.commit` and
  `verify.diff` against the reviewed target and candidate. A shared
  48 KiB budget covers these two Git tools for the reviewer turn. The
  package check, two pinned evidence tests, library build and fake ACP
  `plan_to_delivery.py --toolkits` passed. The Iroh scenario checks the
  live schemas, matching candidate OIDs, the expected patch, and foreign
  Project refusal. Single-Project wiring, budget exhaustion coverage,
  receipt enforcement and Verify skills are still open.

- Build Leader approval authority passed the package check and eight
  focused tests across the Leader authority and shared admission suites.
  The tests cover lease matching, mode changes and stale Build, owner,
  mount, Verify and Merge refusal. Live writes still need the durable
  script ID, approval wait, scoped mount and decision route wiring
  described in the [Leader approval brief](briefs/toolkit-parity/leader-build-approval.md).

- Captain and Build Leader discovery now return their Rust `subagent.run`
  summaries and schemas. The durable script scope selects the declaration,
  and the active grant still filters visibility. The isolated package
  check, eight declaration tests, library build, `plan_exploration.py`
  and `plan_to_delivery.py --leader-takeover` passed over Iroh with fake
  ACP. Onboarding declaration parity remains open.

- Bash stdout read faults after a captured prefix now have focused
  coverage for both saved commands and filters. The receipt reports
  interruption and truncation with no exit code. The saved command
  retains the prefix and a filter fault leaves its original spool
  readable. The package check, all 15 capture/spool tests, library build
  and the fake ACP `plan_to_delivery.py --toolkits` Iroh regression passed.
  The read fault is injected in the focused tests. Rust's separate
  cleanup-unproven result remains open.

- Assessment reservation now loads the current Worker or Merge assignment,
  pins a private empty cwd, and returns a durable binding with the
  owner-frozen instructions and prompt. The isolated package check and all
  56 combined Assessment tests passed, including the four reservation
  cases. Worker notice production and claiming, the Merge trigger, public
  recovery, and Iroh acceptance remain open. The next Worker producer
  should port the Rust notice scan, exact claim and startup fence in
  `apps/host/src/workers/recovery/store.rs` before wiring runtime launch.

- Specify Code Mode discovery returns the Rust `specify.propose` prompt
  and nested argument schema under the active grant. Focused tests verify
  the complete schema and prompt, search, and omission outside the grant.
  The package check, all four Specify and Leader declaration tests, and
  the library build passed. `plan_to_delivery.py --toolkits` passed over
  Iroh with fake ACP, checking the declaration before staging a real
  specification revision. Namespace and inline metadata parity remain
  separate checks.

- Bash capture keeps the spool descriptor and exclusive lease through
  settlement. Recovery skips a live writer and reconciles the committed
  prefix after close. A settlement failure leaves the sealed spool
  available for explicit retry without replacing the original process
  outcome with an interrupted receipt. Direct stdout read failure coverage
  stays open.
- Build Leader discovery exposes the schema and summary for
  `orchestration.status`, `worker.message`, and `work_slice.manage`
  under the live grant. Other role declarations remain open.
- The isolated package check, 15 focused tests, and shared library build
  passed for both changes. The disposable fake ACP Iroh fixtures
  `plan_to_delivery.py --toolkits` and `--leader-takeover` passed on
  the final build. The initial Toolkit run stopped on a completed Leader
  turn with `store_unavailable` after exercising the Bash spool.

- Workspace scans normalize dot components and repeated or trailing
  separators in granted relative paths. Parent traversal, `.git` and
  absolute paths remain refused. The isolated package check, build, and
  all 24 scan and permission tests passed. Iroh `--restricted-single`
  verified a named Project read using `./README.md/` through the Restricted
  admission path and passed the existing crash and consent scenarios.

- Specify background subagent recovery has eight focused tests with
  injected authority, including a single successor claim, stale parent
  refusal, and refusal when the witness or effects change before commit.
  The production authority still lacks the live delivery channel and
  wake bridge. The scheduler does not yet park a verified native
  pre-offer attempt. Public Iroh resume remains open.

- Completed Leader CodeDB queries the saved Project snapshot. The package
  check, six focused Leader tests and library build passed. Iroh
  `plan_to_delivery.py --toolkits` passed with and without the pinned
  scanner. The completed Leader found its Project symbol, refused a
  foreign Project, and lacked the grant when the scanner was unset.
  An initial run used an unsupported profile symlink and another stopped
  on an intermittent Worker skill read before reaching Leader Done.

- Bash capture append failure preserves the saved prefix and process exit
  code. Settlement persists truncation, and a completed filter with failed
  capture reports a failed pipe. Three focused cases, the package check,
  build and `plan_to_delivery.py --toolkits` all passed in the isolated
  snapshot. The focused run injects an append failure through SQLite.
  Direct stdout read-error coverage and run-long writer locking stay open.

- Workspace grep shares exact serialized-row budgets between live and
  pinned scans. Fourteen focused grep/scan tests cover contextual budgets,
  UTF-8 clipping, Unicode, repeats and Rust-incompatible syntax. The
  isolated package check, library build and `plan_to_delivery.py --toolkits`
  passed. Fake ACP verified the trailing verbose comment with ignore-case
  in both Worker and Verify after correcting the fixture's regex. Engine
  ceilings and other scan path/default differences remain open.

- Bash spool settlement seals the pinned descriptor to owner-read `0400`.
  The isolated package check, all eight `bash_output_tests.blood` cases,
  library build, and `plan_to_delivery.py --toolkits` passed. The live
  fixture verifies `0400`, replay in the owning attempt, and refusal from
  another attempt. Focused tests cover interrupted recovery, legacy spool
  sealing, and retry after receipt publication fails. Capture-failure
  status and a run-long writer lock remain open.

- Toolkit and Code Mode are the next acceptance targets. Work on native
  Pi is paused after the JSONL framing starter. Native providers are
  scheduled for the last implementation wave.
- Pi runtime identity and witness validation, plus the Vibe ACP adapter,
  live under `src/harnesses/providers/` with their focused tests. The
  common agent catalog, selection and adapter contracts live under
  `src/agents/`.
- Discovery validates the final granted catalog, including synthesized
  declarations. All five focused discovery tests passed, including the
  regression for distinct tool names that map to one JavaScript global.
- Canonical patch now uses Myers with compact cleanup and replacement
  ordering. All 16 focused patch and discovery tests passed. The rebuilt
  Blood Host passed `plan_to_delivery.py --toolkits` over Iroh with fake
  ACP, including the exact repeated-line diff for a move. The 2,200-line
  fixture preserves two localized hunks above the former matrix budget.
  Inputs beyond the new search limits use a bounded replacement fallback.
- The shared web runtime keeps Captain, Leader and Explore overflow under
  the owning conversation, turn and script. The package check, four focused
  web runtime tests, and three disposable Iroh scenarios passed: Plan
  Exploration, Plan-to-Delivery Toolkit, and Leader takeover. Verify
  refused web fetch. Onboarding now exposes review, skill read and
  configured web fetch over its bound ACP loop. All 22 focused tests and
  `projects_parity.py --onboarding` passed over Iroh with fake ACP. The
  fixture refused a stale binding, read the turn-owned overflow after
  restart, confirmed and applied the managed review, and exercised the
  legacy helper timeout and process cleanup.
- Assessment submission now has a transaction boundary for the active
  attempt and a role-local result dispatcher. The focused storage fixture
  checks rejection of stale parent authority, foreign turns, invalid
  payloads and duplicate submissions. Production Worker and Merge owner
  bindings and launch remain open.
  The reservation and submission modules passed all eight focused
  Assessment tests. The reservation transaction writes the session and
  original attempt together. Admission distinguishes the caller that
  claimed launch from a retry observing an already-running attempt, and
  refuses mismatched active attempt or revoked parent authority.
  `blood check --all-errors` and all seven `assessment_settlement_tests.blood`
  cases passed with fake owners. The settlement transaction compares the
  provider result with the exact stored submission, refuses inactive
  attempts, requires a native pre-offer witness and an empty effects
  record for interruption, and rolls back the successor advisory and
  terminal state together if publication fails. Original completion
  returns its result without publishing a successor advisory.
  The ACP runner now passes its verified submission through the shared
  settlement outcome. The worker's fake ACP suite covered the bound grant,
  invalid payloads, stale ownership, cancellation, and process cleanup.
  The integration rerun passed `blood check --all-errors` and all six
  `assessment_acp_tests.blood` cases after fencing settlement to the caller
  that claimed the attempt. The pre-claim cancellation test verifies the
  attempt stays reserved and produces no settlement outcome.
  The current wave also has independent briefs for the
  [Worker owner](briefs/toolkit-parity/assessment-worker-owner.md),
  [Merge owner](briefs/toolkit-parity/assessment-merge-owner.md), and
  [recovery journal](briefs/toolkit-parity/assessment-recovery-journal.md).
  The recovery journal classifies interrupted attempts and atomically
  reserves a single successor with its aggregate receipt. Eight tests
  passed in a disposable package, covering replay without launch, receipt
  failure rollback, stale ownership, and changed or missing witness proof.
  Settlement and recovery now share the transactional no-effects check.
  The shared checkout passed `blood check --all-errors` and all 15 tests in
  `assessment_recovery_tests.blood` and `assessment_settlement_tests.blood`.
  Native checkpoint, position and continuity writes, production owner pin
  checks, and headless acceptance remain open.
  The Merge owner reconstructs authority from inherited Rust rows and
  checks persisted review, receipts and checkout pins, including refusal
  after a moved Mission branch. The ACP runner now persists partial text
  against the active attempt with Rust's 32 KiB byte limit. This makes an
  observed text delta visible to the recovery no-effects check. The shared
  checkout passed `blood check --all-errors` and all 11 Merge owner and
  fake ACP cases, including durable partial output and a separate result.
  Blood's existing Merge paths do not yet write the Rust-compatible
  `mission_merge_operations` journal. The owner can read that authority
  from existing rows, and the live repair producer still needs wiring.
  The Merge journal producer patch passed `blood check --all-errors` and
  four tests in an isolated snapshot after its Pi worker exited. The tests
  cover authorization replay, live and parked rows accepted by the owner,
  restart parking, and rollback of a late transition failure. The normal
  Blood Merge route and scheduler still use the existing Merge intent
  store. The new producer still needs an integrated conflict-to-repair
  path and headless acceptance before the checklist item can close.
  The resumed journal handoff tightened canonical UUID v4 validation and
  decodes inherited conflict evidence before checking its Project. The
  final snapshot passed the package check and all four journal tests,
  including refusal of invalid identifiers before any database write.
  The Assessment runtime now composes the selected Worker or Merge owner,
  private session cwd, ACP grant and settlement. The integration snapshot
  passed `blood check --all-errors` and all eight runtime tests. Fake ACP
  proved exact result settlement and replay without relaunch. The tests
  also cover stale owners, cwd validation and Merge pin and cancellation
  checks around dispatch and settlement. Production still needs the
  reservation producer and its Merge/Worker and Iroh entry points.
  The Worker owner reconstructs inherited notice authority and publishes
  advice to the parked notice. The combined 11 Worker and Merge owner
  tests and package check passed after correcting the Merge fingerprint
  to include the Build ID. The shared fixture compares both owners on
  the same approved input. Live routing and full Worker adjustment graph
  parity remain open.
- The latest discovery and Git evidence changes passed all ten tests
  in `discovery_tests.blood` and `git_evidence_tests.blood`.
  Discovery now supplies Rust's default description and signature guide
  for undeclared role namespaces. Git evidence derives attributes from
  HEAD for live reads and from the pinned commit for pinned log/show.
  The new Git fixture checks an uncommitted binary attribute and a later
  HEAD that differs from the reviewed commit. The rebuilt library passed
  `plan_to_delivery.py --toolkits` over Iroh with fake ACP, including
  the live Worker's `script.manage` search and default namespace metadata.
- Overflow artifact reconciliation runs at Iroh startup under the artifact
  receipt writer lock. All five focused reconciliation tests passed,
  including a rolled-back publication and a contended live writer.
  The Forge probe build, Blood package check and library build passed.
  `toolkit_artifacts.py` verified removal of an unreceipted final file and
  a staging file before Iroh serves requests. It also verified that a
  committed receipt remains readable after restart and that unrelated
  files and symlink targets are preserved.
- Assessment startup reconciliation matches the Rust startup transition.
  `toolkit_artifacts.py` ran against a rebuilt Blood Host with an inherited
  Rust database and two Iroh restarts. Reserved and running attempts
  became unknown. Partial text, completed submissions and interrupted
  rows survived both restarts. The Blood package check and build passed.
- Completed Mission Leader admission recognizes both lifecycle Done and a
  landed Blood multi-Project merge receipt for the current Build revision.
  The read-only grant uses the saved Build tree instead of provisioning a
  Specify draft. The package check, 12 focused Leader and Assessment tests,
  and rebuilt `plan_to_delivery.py --toolkits` passed. The headless fake
  ACP turn after merge and restart read delivered `RESULT.md`, listed
  Workers, rejected write, takeover and subagent tools, and left HEAD
  unchanged. Canonical scan and remaining Rust Lead Done declarations
  stay open.
  The configured web-fetch follow-up matches Rust's discovery copy and
  single-Project declaration flag. The expanded fixture checks discovery,
  invocation, UTF-8 clipping and Iroh overflow readback after restart,
  while retaining the read-only assertions. Python syntax validation,
  `blood check --all-errors`, the shared library build, and
  `plan_to_delivery.py --toolkits` all passed.
- Worker scan now resolves exact registered Project names alongside IDs
  using the Host-bound grant in both the tool dispatcher and Restricted
  admission. Foreign selectors fail before reaching the scan or consent
  ledger. The scan worker passed four Restricted scan tests and seven
  Project selector tests before the admission wiring. The headless
  fixtures now exercise named selectors in Full Access and Restricted
  Workers. `blood check --all-errors`, 23 permission/continuation/scan
  tests, and the shared library build passed. Both `--restricted-single`
  and `--toolkits` passed over Iroh with fake ACP and disposable data.

## Landed in `11809f28`

- Pinned Blood 0.0.23 in the [Nix flake](../../flake.nix). Organized Blood source under `src/`, module tests under the module's `__test__/`, and cross-module tests under `tests/`.
- Proved the Iroh-to-Blood call path over loopback. The [Rust probe](../../apps/host-blood/iroh/src/main.rs) handles streams, and the [Blood dispatcher](../../apps/host-blood/src/transport/iroh.blood) generates replies. Removed the early HTTP and WebSocket prototypes from the Blood Host.
- Ported Project list and register to the [Blood Project domain](../../apps/host-blood/src/projects/). The [parity harness](../../apps/host-blood/tests/projects_parity.py) compares status and body against Rust Host HTTP. It covers invalid paths, linked-worktree deduplication, independent clones, insertion order, and persistence after reopen.
- Verified 26 Blood tests, zero lint findings, the shared library build, the locked Forge build, Iroh smoke, and Project parity. The [Blood Host README](../../apps/host-blood/README.md) records the verification commands.

## Open constraints

- The local Iroh Host has a persisted identity. Peer admission and direct
  and HTTPS relay connectivity passed over isolated Docker networks.
  Physical-machine verification remains open.
- Blood and Rust share Reylo migrations, including the
  [guarded Worker permission trigger](SQLITE.md). Packaged verification
  covers fresh bootstrap, Rust Project adoption and supported active
  Build cutover. See the [open checklist](MAP.md#open-acceptance-checklist)
  for remaining inherited Worker states and other coverage gaps.
- The Rust Host remains runnable as the reference and fallback.

## Standalone Iroh Host

- The [Iroh executable](../../apps/host-blood/iroh/src/main.rs) can run as a persistent Host process. It reports the endpoint address and shuts down on SIGINT or SIGTERM. A separate CLI process sends requests over Iroh while Blood handles the response.
- The [parity harness](../../apps/host-blood/tests/projects_parity.py) now checks health, Project registration, SIGTERM, and reopening the same database after restarting the Host.

## Conversation subscription fixture

- A separate Iroh client subscribes to `plan/captain` using the existing `after_seq` cursor shape. Blood turns an atomically replaced fixture into activity envelopes. Rust carries newline-delimited frames over a dedicated Iroh protocol.
- The end-to-end harness passed live delivery, health during an open subscription, reconnect and ordered replay without duplicates, and resync for a future cursor. The feed is fixture-backed and currently supports text deltas for one conversation.

## Project-to-Plan integration

The Project → Plan → agent integration runs over Iroh against a disposable
Host database and fake Vibe ACP process. The end-to-end harness verifies
Project-scoped acceptance, committed text and terminal events, duplicate
submission, transcript and cursor replay after restart, and recovery of an
unfinished turn as interrupted with its partial text. The database is the
Host's own migrated schema. A credentialed provider run is still open.

## Onboarding coordinator

The Blood coordinator supports Prepare, Start, and Message through fake
storage and agent adapters. It preserves the Mission and transcript,
commits agent deltas before exposing them, and checks the current proposal
and attempt before calling the Git review adapter. All 14 focused Blood
tests passed and package check and lint were clean.

The standalone fixture now uses a SQLite Onboarding store and appends
activity to the migrated Host journal in the same transaction as each
transcript change. It saves the exact reviewed draft and approval with
their Mission and attempt IDs before allowing completion.

## Onboarding Git review

The Blood Git adapter captures preflight changes and a bounded diff from a
detached draft worktree. Completion checks the approved proposal and the
current checkout, rejects overlapping changes, and can retry an already
applied review. Focused tests use disposable Git repositories.

Review now carries the Rust Host's remaining Git protections. Capture refuses
a changed path whose `.gitattributes` sets a `filter` driver or a
`working-tree-encoding`, and refuses more than 512 changed paths. Completion
rechecks the repository's filters, refuses a checkout with a merge, rebase,
cherry-pick, revert, sequencer, or bisect in progress, and treats `AGENTS.md`
and `.agents/sakti.json` as part of every review, so a branch that advanced
by changing a setup file is a conflict even when the draft left it alone.

## Managed draft worktrees

The [Worktree adapter](../../apps/host-blood/src/projects/onboarding/worktree.blood)
owns the draft lifecycle. `Worktree.provision` creates
`<draft root>/onboarding-worktrees/<mission id>` as a detached linked worktree
of the registered Project checkout, and `Worktree.reopen` validates a saved
`ManagedDraft` against it. Provisioning is idempotent: a repeated call
answers the same draft and leaves its edits alone, and a draft is only ever
repinned to a newer base when it is pristine. A mission ID that is not a
canonical UUID, a moved checkout, a plain directory at the draft path, a
missing draft, a draft pinned at another base, or a draft of another
repository is refused with an explicit `ReviewError` instead of being
adopted or recreated.

The seam needs `DraftRoot`, a Host-owned absolute directory that already
resolves to itself; provisioning creates `onboarding-worktrees` inside it
with mode `0700`. Ten focused tests drive the real adapter over disposable
repositories and cover creation, reopen, repeated provisioning with edits,
repinning, every refusal, the shape `Review.capture` accepts, and a replay
that reopens both worktrees and receives the already applied commit.

## Onboarding Vibe readiness and wire draft

Fake ACP tests cover the private provider working directory, one fresh
session per run, ordered text, and cleanup after refusal or malformed
output. The live readiness smoke test is opt-in and has not been run with
an account. The [Onboarding wire guide](ONBOARDING-WIRE.md) records the
fixture requests and the reference contract.

## Project-to-Onboarding integration

The [end-to-end harness](../../apps/host-blood/tests/projects_parity.py)
uses a separate Iroh client, a migrated SQLite fixture, fake Vibe ACP,
and a detached Git worktree. It exercises idempotent Prepare, Start,
Message, live output, a process kill during the first turn, and transcript
and cursor recovery. It captures a diff, rejects a stale confirmation and
completion without approval, saves explicit approval across a restart,
and applies the reviewed diff. A repeated completion returns the same
commit OID.

Verified with `blood check --all-errors`, `blood lint` (zero findings),
`blood test` (132 passed), and the shared-library build. The standalone
Iroh smoke and parity commands in the [Blood Host README](../../apps/host-blood/README.md)
both passed.

## Managed Onboarding storage

[The SQLite adapters](../../apps/host-blood/src/projects/onboarding/sqlite.blood)
run over the Host's migrated database and never create schema. The Host's
[`onboarding_missions`](../../apps/host/reylo/schema.sql) table decides a
Project's Mission identity, and `project_onboarding.document` stays the
authority for a Rust-created Mission's workflow, phase, and permission mode.
Turn state and the saved review live in `blood_onboarding`; the Host-owned
draft identity, the completion result, and the phase live in
`blood_onboarding_managed`. Migration `20261225163216_blood_onboarding_storage.sql`
adds both tables, so a fresh Host and a released Host converge on one schema.

`Store.prepare` is an atomic get-or-create that adopts an existing Rust
Mission: it keeps that Mission's ID instead of allocating a second one, and
keeps its recorded `full_access` or `accept_edits` mode and `ready` phase.
`MissionStore.stage_review` binds the exact review to the active completed
attempt and rejects a stale attempt or a second proposal. `record_completion`
refuses an unconfirmed review, records the applied commit once, replays the
same commit on retry, and rejects a different commit for the same review, so
the coordinator can recover a commit Git applied before SQLite recorded it.
Recovery interrupts the active attempt, keeps committed partial text, and
appends the matching journal event in the same transaction as every transcript
change.

Nine focused tests drive the pinned Blood SQLite engine on a throwaway
database: idempotent Prepare, reopen on a new connection, adoption of a Rust
Mission, draft identity, stale review and stale attempt rejection, approval
before completion, completion replay, the Git-ahead recovery gap, atomic
transcript and journal writes, activity paging, and restart recovery. Two Host
migration tests cover a fresh database and the upgrade from the prior tracked
schema, including preservation of the Rust document and permission mode.
Verified with `test-host --test host_db_migrations onboarding` (2 passed),
`blood test` on the onboarding tests (43 passed), and `blood lint` (zero
findings). The parity harness does not yet compare the onboarding tables
against the migration the way it does the Plan writer; the integration owner
should extend that check with the combined test.

## Managed Onboarding Iroh reads

Mission, reviewed Git diff, and paginated activity reads are registered in
the Iroh dispatcher. The standalone parity run passed on the migrated
database, including the new reads, cursor replay, and repeated completion
with the saved commit OID. This run used the existing draft fixture.

## Code Mode over PsychoScript

The toolkit layout mirrors the Rust Host under `src/toolkits/`. After the
move, `blood check`, lint, all 242 Host tests, all seven helper tests,
the helper and shared-library builds, Iroh smoke, and parity passed.

The [Code Mode toolkit](../../apps/host-blood/src/toolkits/codemode/) owns the frame
protocol, per-turn catalog, Host-side deadline, and run lifecycle. The
[Onboarding module](../../apps/host-blood/src/projects/onboarding/ready.blood)
owns `onboarding.ready` validation. Frames are newline-delimited JSON with
the same shape and 8 MiB cap as the
[QuickJS helper IPC](../../crates/codemode-helper/src/ipc.rs); a truncated pipe, a mismatched
`call_id`, a non-result frame, and an abort each map to a distinct `RuntimeError` instead of a
guess. `Calls` keeps call correlation and a total-call budget per run; `Deadline` bounds a run
on the monotonic clock and outranks whatever the runtime reports; cancellation is a service
checked before the run, before a call, and after the run.

The turn's [catalog](../../apps/host-blood/src/toolkits/codemode/catalog.blood) is the only authority a
script has: a dotted tool name becomes a JS identifier (`onboarding.ready` is reached as
`onboarding_ready`), an unissued name has no binding at all, and a name the turn did not issue
is refused rather than dropped. `onboarding.ready` keeps the Rust handler's shape — strict
arguments, summary and handoff bounds, four workflow-skill groups — and returns its
`staged`, `validated`, `already_staged`, or `rejected` JSON. Staging goes through the
`ReviewGate` seam, so a stale Mission or attempt cannot stage, `validate_only` inspects the
draft and leaves the review unchanged, and a second call in one turn cannot replace the first.

The [helper build](../../apps/host-blood/psychoscript-helper/build.sh) pins
Psychoscript v0.21.0 in its own Blood workspace. It uses the pure VM and
bridges one outstanding tool call at a time over stdio. The Host owns
the deadline, reaps the helper, and resolves the Mission and attempt for
every tool call. The managed path records the reviewed tree against the
running attempt and exposes it after successful completion. Failure or
restart recovery discards a review staged by an unfinished turn.

The test provider uses a session-scoped ACP extension. Production agent
tool discovery, worktree editing tools, explicit cancellation, and
resumption of a suspended VM are open.

## Managed Onboarding end-to-end

The standalone Iroh parity harness passed with an empty Host data
directory for drafts. Prepare created the linked worktree. Fake ACP
submitted JavaScript to the real Psychoscript helper, which validated and
staged a review through a Host binding. The harness reopened the Host,
replayed activity, applied the explicitly approved diff, and got the
same persisted commit OID on retry. A separate test used a blocked helper
process and verified that it was reaped after the deadline and that no
review was exposed.

Verification included 192 Blood Host tests, seven Psychoscript VM tests,
the helper's stdio round trip, the shared library build, Iroh smoke, and
the parity suite.

## Next slices

1. Connect the managed ACP provider to Code Mode tool discovery and scoped workspace operations.
2. Fill out the Onboarding reads, activity history, and remaining actions against the [original stream contract](../architecture/protocol.md#chat-activity-stream).
3. Run the full Rust Mission lifecycle against a database carrying [the adopted trigger guard and Plan tables](SQLITE.md).

## Specify end-to-end

The standalone parity harness seeds an approved, single-Project delivery
Mission on the migrated Host database. Blood creates its worktree, advertises
the turn grant to fake ACP, runs the correlated call in Psychoscript, and
persists the proposal and activity in the existing Specify tables. A separate
Iroh client reads the revision, replays activity after restart, and confirms
the exact revision. The harness checks that script writes land only in the
Mission worktree and that a parent-directory read is refused.

Verified with `blood check --all-errors`, `blood lint` (zero findings),
`blood test` (242 passed), the Blood shared-library build, and the Iroh
parity harness. The final run also checks a write outside the Mission's
Project and duplicate approval without an extra operation receipt.

The standalone path is enabled with `SAKTI_BLOOD_SPECIFY=1`. It currently
uses the configured Vibe defaults and a single Project per Mission.
Provider-account verification and race-safe descriptor-relative filesystem
access remain open. Keep the workspace write path in the
controlled test environment until the filesystem boundary can enforce
containment across concurrent path changes.

## Specify lifecycle and proposal validation

The [Specify lifecycle](../../apps/host-blood/src/missions/specify/lifecycle.blood)
now owns turn start, claim, append, finish, and restart recovery over the
existing Host schema. Every write commits the `specify_turns` row, its
`specify_operations` receipt, and the `chat_stream_events` envelope in one
`BEGIN IMMEDIATE` transaction. An exact repeated start replays the saved
queued turn; overlap is refused as busy, and a conflicting
retry with a request-id conflict. Recovery ends running turns as interrupted
while retaining their committed partial reply and leaves queued work for the
runner.

The [validator](../../apps/host-blood/src/missions/specify/validation.blood)
mirrors the Rust checks for the 48 KiB body, the 64 KiB serialized revision,
Project membership, and the deliverable identity, ownership, prerequisite,
reference, and cycle rules. A successful turn promotes its staged proposal
in the completion transaction; a failed or interrupted turn drops the staged
proposal, so `review` never exposes an uncommitted revision. Confirmation acts
on exactly the current revision, records an operation receipt, and replays the
same confirmed result across restart. The Rust-shaped optional
`verification_check` field decodes when reading adopted revision rows.

Focused checks: `blood test src/missions/specify/__test__/validation_tests.blood`
(8) and `blood test src/missions/specify/__test__/lifecycle_tests.blood` (3).
The lifecycle layer needs no schema change; proposal staging reuses
`specify_operations` with `kind='save'` and `result_key='pending'`. Gaps for
integration: `contract.Proposal` cannot express `verification_check` or
reference selections, and the public `Specify` service still needs the
scope-derived turn/revision mapping.

## Scoped workspace tools

The [workspace tools](../../apps/host-blood/src/toolkits/workspace/files.blood) now serve
`workspace.read_text`, `workspace.search_text`, and `workspace.write_text` behind
the shared [`Files`/`Access` contract](../../apps/host-blood/src/toolkits/workspace/contract.blood).
Every call takes its `RunScope` and Project from the turn, asks `Access` for the
grant, and never derives either from script arguments. A stale attempt and an
ungranted Project are refused before the filesystem is touched.

Path policy lives in [paths.blood](../../apps/host-blood/src/toolkits/workspace/paths.blood):
a request is a plain relative spelling (no `..`, absolute path, `.`, empty or
doubled component, NUL, or `.git`), and the resolved path must still sit under the
canonical mount root. A symbolic link out of the mount is refused on read, on
search, and on write, and search never follows or reports links at all. Reads and
writes are bounded at 1 MiB, reads refuse binary and multiply-linked files, search
skips `.git`, binary, oversized, and multiply-linked files and answers sorted,
deduplicated relative paths, and a search bound trips `limit_exceeded` instead of
silently truncating.

Writes are compare-and-swap against the whole previous contents (absent means
creation only) and publish through `std.sys.Fs.write_atomic`, so a stale value, a
read-only grant, a replaced path, or a non-directory parent leaves the target
unchanged and no temporary sibling behind. `write_text` rechecks the attempt and
re-resolves the path immediately before the effect.

Focused checks: `blood test src/toolkits/workspace/__test__/paths_tests.blood` (4) and
`blood test src/toolkits/workspace/__test__/files_tests.blood` (10), both against real
disposable worktrees. The binding shapes, bounds, failure codes, and the
filesystem limits for race-safe containment are in the
[binding handoff](briefs/specify/workspace-bindings.md). Gaps for integration:
`std.sys.Fs` has no descriptor-relative mutation, so containment keeps a
resolve-to-rename window the Rust Host closes with `openat2`; the contract's
`Error` has no not-text variant; and `search_text` cannot report truncation.

## Specify Iroh wire

The [Specify wire slice](../../apps/host-blood/src/transport/specify_wire.blood)
serves `POST /v1/missions/{id}/turns`, `GET /v1/missions/{id}/conversation`,
`GET /v1/missions/{id}/specification`,
`POST /v1/missions/{id}/specification/approval`, and
`GET /v1/chat-stream/specify/{id}` against the
[`Specify` contract](../../apps/host-blood/src/missions/specify/contract.blood). A
new turn answers `202`, its exact replay `200`, and a changed text under the
same `request_id` `409 request_id_conflict`. Confirmation acts on exactly the
saved revision: repeating it returns the same confirmed review, a stale
revision is `409 stale_revision`, and revision `0` is `400 invalid_request`.
The activity page reuses the shared envelope and `before` cursor, with the page
size fixed at `ACTIVITY_PAGE_LIMIT`.

Every projection reads only the contract, so no checkout, worktree, draft, or
absolute path can reach a reply; the test scans every body to pin that. Narrower
than the Rust router: turns are identified by `request_id`, there is no cancel
or revision-save route, `recovery_build_id` is refused with `422
recovery_unsupported`, approval has no operation `request_id` (the revision is
the replay key), and a stale approval omits the authoritative specification.
The integration owner still registers these routes in `iroh_dispatch` and wires
the real service; the route seams are listed, with parity examples, in the
[Iroh wire handoff](briefs/specify/iroh-parity.md).

Focused check: `blood test src/transport/__test__/specify_wire_tests.blood`
(12 passed), with `blood check` and `blood lint` clean.

## Build approval through Worker diff

The [Iroh runner](../../apps/host-blood/src/transport/build_runtime.blood)
selects a saved Blood Build authorization, materializes its single Work Slice,
and claims a fresh attempt before starting ACP. The Worker pins the approved
Project base in a managed worktree and saves its diff and terminal activity
through the [Work Slice store](../../apps/host-blood/src/missions/work_slices/slices.blood).
Recovery interrupts running attempts and leaves queued slices available.
This slice ends at `awaiting_integration`.

The [separate-process parity harness](../../apps/host-blood/tests/projects_parity.py)
uses an approved Specify revision and fake ACP with real Psychoscript. It
checks stale revision refusal, the resulting worktree diff, and saved
activity replay over Iroh after restart. Repeating Build approval returns the
same authorization with one provider prompt across both Host processes.
The original checkout has no Worker edit.

`nix develop -c test-host --test host_db_migrations --no-fail-fast` passed all
14 cases. The final-report upgrade fixture now starts from the historical
Reylo migration prefix. `fmt-check`, `build-host`,
`blood check --all-errors`, `blood test` (278 passed), `blood lint` (zero
findings), the shared-library build, Iroh smoke, and full parity passed. The
run rebuilt the Blood shared library and reused the Iroh probe and the pinned
Psychoscript helper.

## Integrate a Work Slice and Verify

With `SAKTI_BLOOD_VERIFY=1`, the standalone runner applies one completed
Worker patch to a private Git index at the frozen Build base and publishes a
deterministic commit to the Host-owned Mission ref. Replaying the same result
returns the same commit. A divergent ref or conflicting patch preserves the
Worker result and records an integration blocker. The registered checkout,
target ref, and Worker worktree retain their existing contents.

The [delivery receipt](../../apps/host-blood/src/missions/integration/results.blood)
links the approved revision, Worker attempt, published commit, and review
verdict. The Work Slice reads as integrated once the commit is recorded.
Verify checks an approved pinned-base script in Bubblewrap against the
integrated commit, then gives the frozen specification and patch to a
tool-free ACP reviewer. A pass opens `in_review`. A failed check blocks
review, and recovery records an interrupted reviewer with the pinned
commit intact. Worktree-sourced scripts remain blocked in this slice.

The Iroh parity harness checks the published commit with Git, verifies that
the original checkout still has its previous head, exercises passing and
failing pinned checks, and verifies both completed and interrupted review
recovery in separate Host processes. It uses fake ACP and real Psychoscript.
The delivery projection reads the receipt and diff in one SQLite snapshot;
the store waits briefly on WAL lock contention.

Verification passed with `fmt-check`, `build-host`,
`test-host --test host_db_migrations --no-fail-fast` (14 passed),
`blood check --all-errors`, `blood test` (286 passed), `blood lint`
(zero findings), the rebuilt shared library, Iroh smoke, and full parity.
The run reused the Iroh probe and pinned Psychoscript helper.

## Single-Project Merge and Done

Verify now records a review ID, target branch, and exact target tip alongside
the Mission commit. An explicit Merge approval over Iroh queues those pins
in SQLite. The Git runner prepares an expected-old ref transaction, updates
the clean registered checkout, and commits the target and operation witness
together. The Merge receipt records Done. If the process stops after the
Git commit, a later tick observes that witness and records the same outcome.
An ambiguous checkout blocks the operation without an automatic reset.

The [parity harness](../../apps/host-blood/tests/projects_parity.py) covers
incorrect review IDs, replay and conflicting request IDs, fast-forward and
checkout contents, receipt recovery, a dirty checkout, and a moved target
that returns the Mission to blocked Verify. This slice accepts a reviewed
fast-forward for one Project. Reviews created before target pinning cannot
authorize Merge. Combined review for diverged targets and Merge across
several Projects remain follow-on work.

Verified with `fmt-check`, `test-host --test host_db_migrations --no-fail-fast`
(14 passed), `build-host`, `blood check --all-errors`, `blood lint` (zero
findings), `blood test` (290 passed), the rebuilt shared library, Iroh smoke,
and the full separate-process parity run.

## Combined review of a diverged target

Verify computes the candidate from immutable Mission and target commits.
For divergence it builds a deterministic two-parent commit, runs the
approved check against that tree, and gives the read-only reviewer its
diff from the target. A passing verdict stores the candidate and a new
review ID. Merge recomputes the candidate from the same pins before the
existing Git transaction and records its commit in the receipt.

`POST /v1/missions/{id}/verify/retry` queues a fresh review after a blocker
without rerunning the Worker. An unresolved Git conflict records
`merge_conflict`; the target checkout retains its content and tip.

Verified with `fmt-check`, 14 Forge migration tests, `build-host`,
`blood check --all-errors`, 290 Blood tests, zero lint findings, shared
library build, Iroh smoke, and full separate-process parity. The parity run
covers fresh approval for the two-parent candidate, replay after restart,
and a conflicting candidate that leaves the target unchanged.

## Multi-Project delivery

With `SAKTI_BLOOD_MULTI_PROJECT=1`, Build admission reads Git pins from the
registered checkouts. The scheduler grants two Worker slots and waits for
durable prerequisite integration receipts. Each Project has a Mission ref
and each attempt has a detached worktree. Verify checks all candidates and
records one review for the graph. Merge preflights the ordered pins before
Git effects and preserves receipts across a partially applied operation.

The [Iroh acceptance harness](../../apps/host-blood/tests/multi_delivery.py)
starts from an approved revision in the migrated database with API and
desktop Projects. It exercises simultaneous ACP Workers, a dependent slice
on the new Mission tip, Bubblewrap checks, one combined review, a missing
checkout before any Merge effect, and a dirty second checkout after the
first Project lands. A restart and a fresh approval complete the second
Project using the saved receipt for the first.

Verified with `fmt-check`, 14 Forge migration tests, `build-host`, the
locked Forge Iroh probe build, `blood check --all-errors`, `blood lint`
with zero findings, and 300 Blood tests. Rebuilt the Blood shared library,
passed Iroh smoke, and ran the multi-Project acceptance and the existing
parity harness as separate processes.

## Plan to multi-Project delivery

The Iroh Mission proposal captures a completed Plan turn and validates the
chosen Projects against that turn's registered scope. Approval writes the
Mission and canonical Project membership together. Specify mounts each
member's managed draft, fences access to the active turn, and retains an
optional pinned-base check on the saved revision.

The [Plan-to-delivery harness](../../apps/host-blood/tests/plan_to_delivery.py)
starts with Project registration and a blank migrated database. It uses
fake ACP and real Psychoscript to drive Plan, Mission approval, a shared
Specify DAG, parallel Build, Verify, and Merge through Done. It restarts
before Specify approval and replays persisted writes after Merge.

The narrow DAG verifier matched 14 recorded and 16 custom held-out cases,
and its canary rejected altered outputs and exit codes. This comparison
covers shared deliverable graph rules. The Blood pinned-base check across
all Project candidates is covered by the Iroh flow.

Verification passed with 308 Blood tests, `blood check --all-errors`,
zero lint findings, a rebuilt Blood shared library, and Iroh smoke. The
Plan-to-delivery, multi-Project partial Merge, and original parity harnesses
all passed. Mission approval uses the existing Reylo schema. The Rust Host,
Iroh probe, and Psychoscript helper were reused.

## Mission Recovery & Control

- The [wave briefs](briefs/mission-recovery/README.md) freeze the shared
  Iroh request types, attempt generation, and test boundaries.
- The typed translation emitted two Worker admission predicates. Blood
  package check passed for the starter. The differential verifier matched
  all 32 flag combinations on the projected Rust predicates and passed the
  canary and gate. SQLite, process cleanup, and restart are outside this
  comparison.
- The multi-Project Iroh runtime accepts Pause, Resume, Cancel, and Retry.
  Resume keeps the attempt and draft at their original base and increments
  the run generation. Retry allocates a new attempt. Permission modes are
  persisted per Mission. The current Worker adapter blocks unsupported
  restricted modes before launching ACP.
- Repair accepts new slices against the current review after Verify requests
  changes or Merge blocks. Earlier integrations and per-Project Merge
  receipts stay available. Merge admission checks the current review inside
  its write transaction, so a superseded review cannot authorize delivery.
- The separate-process recovery scenario reaches Done with two disposable
  repositories, real Psychoscript calls, and fake ACP. It covers a restart
  between Pause/Cancel and Resume/Retry, retained edits, exact command
  replay, restricted-mode dispatch, and fresh Verify after repair.
- Verification passed with 321 Blood tests. After the final lint cleanup,
  the four repair tests, Blood shared-library build, Iroh smoke, and the
  recovery scenario passed again. Blood lint reported zero findings.
- The ordinary Plan-to-delivery scenario remains intermittent during Plan
  and Specify, before Build starts. A build from `f9674794` also returned
  a Plan subscription frame without the expected event on a repeat run.

## Worker Permissions & Provider Runtime

- Blood classifies Worker workspace tools by Mission permission mode. The
  SQLite ledger binds an approval to an exact action and live generation
  and grants one consumption. The guard rechecks the run before dispatch,
  including reads and edits that do not need approval.
- The multi-Project Iroh Host lists permissions and accepts Allow or Deny.
  Single-Project and multi-Project Build both block restricted modes
  before launching the current Vibe adapter.
- The controlled acceptance fixture uses the production SQLite gate,
  shared Iroh handler and real workspace file layer. It exercises Allow,
  Deny, exact replay, stale generations and the resulting filesystem
  effects. Public recovery exercises both restricted-mode blocks and a
  stale answer before completing delivery with fake ACP in Full Access.
- End-to-end approval with a live restricted provider still requires a
  provider that can enforce Host-mediated tool access.
- `blood check`, all 338 Blood tests, the shared-library rebuild, and
  Iroh smoke passed. Recovery over separate processes passed on rerun
  after one Specify fixture run ended with `harness_failed`.

## Restricted Worker Runtime

- Multi-Project Build can dispatch an explicitly configured local ACP
  runtime through Bubblewrap and the Host-mediated workspace dispatcher.
  Native Vibe remains Full Access only. Single-Project restricted dispatch
  is still blocked.
- The guard derives the permission ID from the validated action and live
  run. Pending consent releases the helper. The provider can retry the
  exact action while the turn is active. Allow is consumed once, Deny
  produces no effect, and unresolved permissions prevent a successful
  Worker handoff. Resume and Retry require fresh consent.
- The public Mission history lists the latest 100 permission records
  across attempts and generations. Public responses exclude raw tool
  arguments and workspace file contents.
- The `--restricted` acceptance scenario uses two disposable Git
  repositories, real Psychoscript, a confined fake ACP, and a restarted
  Iroh Host. It drives Allow and Deny through the public routes and verifies
  which edits land at Merge. No real provider account was exercised.
- Verification passed with `blood check`, 354 Blood tests, the shared
  library rebuild, Iroh smoke, and both `--restricted` and `--recovery`
  separate-process scenarios. The final restricted run includes a crash,
  Resume and Retry, expired and stale consent, public Allow and Deny,
  and the expected durable Git effects.

## Host Bootstrap & Local Cutover

- `sakti-host-blood --data-dir DIR` holds the Rust-compatible data lock,
  embeds the shared Reylo migrations, and persists the local Iroh identity.
  The wrapper includes the Blood library, probe, and pinned Psychoscript
  helper. The old explicit-database probe mode remains available.
- Worker recovery, repair, and permission tables are part of the shared
  schema. A packaged restart no longer mistakes them for unmanaged drift.
- Verified 18 bootstrap/identity/ownership tests and 14 Rust migration
  tests with Forge. The assembled development Host passed fresh startup
  through Done and a stable endpoint ID and cursor replay after restart.
- The final `nix build .#sakti-host-blood` output passed Iroh smoke and
  `packaged_bootstrap.py` with fake ACP and the packaged Psychoscript
  helper. Both a fresh data directory and a pre-wave Rust snapshot
  reached Done. A second Host was refused while either runtime held
  the lock. The snapshot retained its Project and the restored backup
  reopened in Rust. The packaged client fixture reconnects from its last
  cursor when the subscription reports transient `stream_unavailable`.
- Restore a pre-cutover backup for rollback. The Rust Host read Projects
  from a database after Blood delivery, but Rust's Build service then
  failed with `store_unavailable`. In-place handback of live Mission state
  remains open.

## Mission Lifecycle Parity

- The Iroh Host exposes a Mission lifecycle snapshot and Resume All.
  Resume All requeues host-interrupted work with the retained Worker
  attempt and worktree. It records per-item progress for replay after a
  partial failure. Paused and cancelled Workers keep their explicit
  Resume and Retry paths.
- Specify supports cancelling an active turn, saving against the exact
  previous revision, and opening a read-only recovery turn tied to the
  approved Build. The recovery runner passes the Build's revision and
  blocked slice context to ACP without granting workspace tools.
- Work Slice adjustment updates the delivery graph transactionally,
  stores the retired state and attempt, and fences new claims and stale
  Worker controls. Verify checks the active graph before starting.
  Build approval replay returns the original graph, while the Build
  read reflects the active slices.
  The canonical Build route shares the delivery graph for one or more
  Projects. Older Blood graphs with a `preparing` authorization remain
  eligible for adjustment and Build-bound recovery.
- The [shared Reylo migration](../../apps/host/reylo/migrations/20261226120002_blood_mission_lifecycle.sql)
  adds the adjustment and Resume All journals. All 14 Rust Host migration
  tests passed.
- The [lifecycle scenario](../../apps/host-blood/tests/plan_to_delivery.py)
  drove Cancel, Save, Build-bound recovery, and Work Slice adjustment over
  Iroh with fake ACP and real Psychoscript. It killed the Host during
  Build, reopened its database, verified retained edits on the resumed
  attempt, and checked the replacement slice's file after Merge reached
  Done. The scenario registers and approves its Mission through the
  public routes.
- `blood check`, all 370 Blood tests, the shared-library build, and the
  Iroh health and unknown-request smoke passed. Both the `--lifecycle`
  and `--recovery` Iroh scenarios reached Done.

## Agent Configuration & Selection

- The [wave briefs](briefs/agent-configuration/README.md) record three
  typed translation starters. The generated Blood package and shared
  contract passed `blood check` before dispatch.
- Catalog, profile/model preferences, role preferences and selection, and
  Iroh settings wire passed 5, 4, 4 and 5 focused tests respectively.
  The integrated Blood package passed `blood check`.
- The additive Build selection migration passed all 14 Rust migration
  tests with Forge. Canonical Build captures Worker and Verify
  selections together. Already admitted Builds without a binding use
  the managed default on recovery.
- The separate-process `--agent-configuration` Iroh scenario ran a
  Mission through Done. Two fake ACP profiles used distinct models.
  Updating preferences while Workers were active left their Build
  snapshots intact, including the downstream Verify selection. After
  restart, Plan and Specify replayed their previous turns and a new
  Plan turn used the new default.
- `blood test` passed all 388 tests. Iroh passed the health and
  unknown-request smoke checks and the `--lifecycle` regression.

## Global Plan & Exploration

- The [wave briefs](briefs/plan-exploration/README.md) describe the scoped
  Exploration, Project pinning, read-only evidence, and cancellation
  contracts. The Forge-backed typed translation produced both helper
  bodies and the generated package passed `blood check`.
- Scoped Plan turns now link to durable Exploration records. The
  Iroh Host serves lookup and cancellation, and the Plan ACP runner
  can read and search the immutable Git pins through Code Mode.
- Git pinning passed five focused tests, including linked worktrees,
  rejected checkout identity changes, and full immutable commit IDs.
- Exploration storage passed five focused tests, 13 Plan SQLite tests,
  and two Mission approval tests. Scope pins, partial findings, and
  terminal state update within the corresponding Plan transactions.
- The evidence lane passed two focused tests for immutable reads,
  scope and path guards, and the shared excerpt budget. Cancellation
  passed three focused tests for durable replay and late-write fencing.
- The cancellation receipt migration passed 14 Forge Host migration
  tests and the Rust Host rebuilt.
- The [Iroh acceptance scenario](../../apps/host-blood/tests/plan_exploration.py)
  passed pinned reads after HEAD moved, live cancellation with a reaped
  provider, retained partial findings, identical acceptance replay,
  and reopening the same Exploration and cursor after restart.
- All 403 Blood tests, Iroh smoke, and the Agent Configuration and
  Mission Lifecycle delivery regressions passed.

## Project & Mission Workspace

- The [wave briefs](briefs/project-workspace/README.md) capture the
  Project file and Git reader, Mission views, script discovery, and
  managed runs. The typed translation produced three helpers. Both the
  generated package and the shared contract passed `blood check`.
- The managed run migration passed 14 Forge Host migration tests.
  Blood owns the script journal and admission. The Iroh process owns
  the native child handles through a narrow callback.
- Both script lanes passed five focused tests. Separate Iroh processes
  verified script reuse, stop-before-restart, retained stdout and stderr,
  graceful shutdown recovery, and two-Project Mission views after Merge.
  The Mission view read committed content even after an edit in the
  registered checkout.
- Project views passed three focused tests, including non-UTF-8 path
  identity. An oversized untracked file with a non-UTF-8 name may show
  an unavailable patch while retaining its path identity.
- Mission views passed three focused tests for partial availability,
  current Worker filtering, and Mission membership. The worker kept
  the live-workspace guard and moved receipt filtering out of a
  correlated subquery that bsqlite rejected.
- All 419 Blood tests passed. The Iroh Host was rebuilt with Forge
  and the shared library passed the Iroh health and unknown-request
  smoke checks.
- Script launch requires a verified live workspace. A commit-only
  Mission member can expose its manifest and refuses launch. Recovery
  preserves the latest observed output and changes interrupted run
  records without relaunching a script.
- The final Workspace Iroh run also reopened a Project-only database
  that predates the script journal. The script-run tests passed again
  after that compatibility fix.

## Toolkits & Managed Skills

- The [wave briefs](briefs/toolkits-skills/README.md) cover role grants,
  scoped script control, a revisioned local skill registry, and pinned
  skill delivery. Forge-backed typed translation generated three helpers,
  and the shared contracts and generated package passed `blood check`.
- Four Pi Wireloop DeepSeek workers implemented the lanes. The Iroh
  registry routes publish local Markdown revisions, list metadata,
  and set enablement. Active full-access Workers receive a Project-
  and generation-scoped grant for `manage_script` and `read_skill`.
  The Host stops scripts owned by the attempt after the turn settles.
- The six additive registry and delivery tables passed all 14 Forge
  Host migration tests. All 439 Blood tests passed, and the rebuilt
  library passed Iroh health and unknown-request smoke.
- The Toolkits Iroh scenario reached Done with fake ACP and real
  Psychoscript. It verified Project-scoped skill metadata, pinned skill
  content across publication of a newer revision, cross-Project script
  refusal, process cleanup, and the exact attempt receipt after restart.
  The first run returned `store_unavailable` at Merge. Two subsequent
  runs reached Done.
- The Restricted Worker and Workspace Iroh regressions passed.
- The grants, scripts, and delivery workers each kept one of the three
  translated helpers. Their focused suites reported 5, 6, and 5
  passing tests respectively. Worker feedback identified ownership
  adjustments and transient shared-package compilation failures
  during parallel edits as sources of extra iteration.
- Managed skill download and installation, live grants for other agent
  roles, and Client work remain open.

## Host capabilities in progress

- The [wave briefs](briefs/host-capabilities/README.md) cover Skills,
  activity reconnect, Project Clone, and Iroh peer connectivity. Typed
  translation generated three rule helpers. The generated package and
  the Blood Host with in-place starters passed `blood check`.
- Four Pi Wireloop DeepSeek workers own the implementation lanes.
  Shared wiring and Iroh E2E remain with the integration owner.
- Peer policy is wired to the standalone Host. Six focused Forge tests,
  legacy Iroh smoke, and a separate-process test of allowed and refused
  identities on both ALPNs passed. The direct test uses remote policy
  on loopback. Relay and cross-machine connectivity are still unverified.
- The native Activity subscriber is wired into the standalone Host with
  separate timeouts for opening the stream and writing frames. Four Forge
  tests passed for reconnect, resync, slow-consumer isolation, and shutdown.
  Plan Exploration E2E verified two live subscribers against fake ACP and
  durable cursor replay after restart. This run used the rebuilt probe
  and the existing Blood library. Rerun with the combined wave build.
- Skills install and local inventory routes are wired. The startup hook
  adopts existing Rust-managed installs after database preparation.
  Reylo added three supporting-file and install receipt tables, and all
  14 Forge Host migration tests passed. Plan Exploration E2E passed
  against rebuilt artifacts with a fixture install, Rust skill adoption,
  a supporting-file read after editing the source, live reconnect, and
  restart. All 15 focused Blood Skills tests and Worker Toolkits Iroh
  regression passed. Project inventory publication still needs a live hook.
- Project Clone now accepts the standard Iroh request envelope. All nine
  focused clone and wire tests passed. The standalone Host test cloned a
  local fixture through the Git launch seam, rejected an existing destination,
  preserved failed clone output, and reopened the completed registration.
  A separate health request finished while Git was held. The Iroh runtime
  keeps the Blood library loaded until its blocking request threads exit.
- The rebuilt probe and library passed Clone, peer admission, Plan
  Exploration and Worker Toolkits through Merge after integration. One
  Worker Toolkits run returned `harness_failed` in the API slice. The
  next run reached Done. The fixture now reports provider tracebacks
  when polling the review times out.
- The combined suite passed all 455 Blood tests, all 28 Forge Iroh
  tests, and Iroh health and unknown-request smoke.

## Host Release Candidate

- The [wave briefs](briefs/host-release-candidate/README.md) define
  four lanes and one packaged acceptance flow. Typed translation
  generated the workflow name and Worker generation helpers. Both the
  generated package and Blood Host with the in-place starters passed
  `blood check`.
- Four Pi Wireloop DeepSeek workers own implementation. The parent
  retains the combined Iroh E2E, shared runtime wiring, and migrations.
- The parent verified `plan_to_delivery.py --restricted-single`
  against the previous wave's artifacts. A one-Project common graph
  reached Done after a hard Host stop, stale consent refusal, Resume All
  with the same attempt, and new consent on the next generation.
  Legacy Build compatibility remains in scope for the Worker lane.
- Legacy Rust Build recovery now refuses an interrupted Build Leader
  generation explicitly, and the scheduler leaves its existing Build
  untouched. A legacy Restricted Worker cannot fall back to Full Access.
  The focused recovery, legacy Build, scheduler and lifecycle suite
  passed all 21 tests after aligning the fixture with the migrated
  Resume All schema.
- The existing probe passed direct Iroh admission across two isolated
  Linux network namespaces joined by a veth pair. An allowlisted client
  could use both ALPNs and an unlisted client was refused on both.
  The rebuilt probe also passed direct and relay-only acceptance with
  separate processes. In the relay-only run neither endpoint had a
  direct IP transport. Both modes refused unlisted clients and replayed
  from the last cursor after disconnect. The local relay used HTTP.
  Connectivity between physical machines and HTTPS relay remain unverified.
- The cutover fixture in `apps/host-blood/tests/cutover_fixture.py`
  creates a disposable Rust-written single-Project snapshot through the
  Rust Host API with a fake ACP provider: registered repository,
  approved Specification revision 1, ready Build worktrees, an
  interrupted Build Leader graph turn, and a manifest recording the
  source release, IDs, and matching base/worktree/branch OIDs. Its
  `create`, `adopt`, and `restore` steps are also exposed through
  `packaged_bootstrap.py`. Fresh-root copies relocate SQLite/Git paths
  and filesystem directory identities without mutating the snapshot.
  `restore` reopened the saved Mission in Rust, read the same Build and
  project diff, accepted Resume All, and refused a replacement Build
  retry with `build_in_progress`.
- The parent's `packaged_bootstrap.py active NIX_PACKAGE RUST_HOST_BINARY`
  acceptance case checks the inherited Build ID, an explicit legacy
  resume refusal, unchanged Git heads, and Rust restore. It passed
  using the development launcher with rebuilt artifacts.
- The Reylo workflow migration passed all 14 Forge migration tests.
  Approved workflow instructions are loaded by exact revision for Plan,
  Specify, Worker and Verify. The development Toolkits Iroh test reached
  Done with those instructions, scoped script control and structured
  Worker edits. It seeds an approved workflow and verifies that a newer
  registry revision does not replace the required prompt instructions.
- The post-integration Restricted single-Project Iroh test reached
  Done after crash, Resume All and fresh approval. The combined Blood
  suite passed 469 tests. A subsequent atomic Onboarding confirmation
  change passed `blood check` and all 20 focused Workflow and Onboarding
  tests.
- The Nix package passed active Build cutover and Rust restore. Blood
  retained the inherited Build and refused both resume and replacement.
  The package independently reached Done on a fresh database with
  approved workflow instructions and on an adopted Rust Project
  snapshot. The packaged probe passed relay-only admission and cursor
  replay against the local fixture. Its release artifacts also passed
  the single-Project Restricted Worker crash and Resume All scenario.
  All 30 native Iroh tests passed through Forge.

## Host handoff and recovery

The [wave briefs](briefs/host-handoff/README.md) assign the four
implementation lanes. Typed translation generated the inherited
generation predicate and Blood Host passed `blood check` with the
in-place starter. The parent owns the integrated E2E.

- The Restricted Worker lane passed 25 focused tests in isolated
  packages. The shared integration now exposes all patch targets to
  the approver without exposing the patch body. The Iroh acceptance
  test covers a fresh structured edit approval and an approved move
  and delete after crash recovery. The shared package and E2E checks
  passed with the rebuilt Blood library. The standalone Mission landed
  the approved edit, move and delete after the restart.
- The parent ran direct and HTTPS relay-only admission and cursor replay
  across isolated Linux network namespaces. The Docker version also
  passed with separate Host and client containers. In the relay case,
  only the HTTPS relay joined both internal networks. Both probes used
  the generated CA with normal certificate verification. These runs
  simulate separate machines on one physical Docker host.
- Plan Exploration Iroh passed against a rewritten catalog head.
  The Plan turn still read revision 1 Markdown and supporting file
  after revision 2 and its different file were stored.

- The Active Build cutover E2E passed with the rebuilt development
  launcher. It adopts a real Rust-written snapshot and retains the
  Build identity. It kills Blood with an approval pending, refuses the
  stale decision after restart, resumes the same Worker attempt with a
  new generation, and lands one Git commit touching the approved
  file through Verify and Merge. Replaying both Resume All requests
  and Merge after another restart leaves the Git tip unchanged. Rust
  reopens the saved snapshot with the original Mission and Build IDs.
  Handoff supports a ready inherited Build before Rust Work Slice
  attempts exist. Unsupported inherited states retain explicit refusal.
- All 483 Blood tests, 14 Rust Host migration tests, and 32 native
  Iroh tests passed. Native Iroh and Rust Host builds used Forge.
- The Nix release package passed active cutover, fresh bootstrap,
  adoption of a Rust Project snapshot, and direct and HTTPS relay
  Docker runs. The restore fixture waits for Rust to reattach the
  Worktree when its diff route briefly returns `worktree_not_ready`.
  Plan Exploration also passed with the release Blood library.
- Current Iroh acceptance is single-machine. The verified Docker and
  network namespace runs cover direct and HTTPS relay-only admission
  and cursor replay with isolated local Host and client environments.

## Host inspection APIs

- The [open acceptance checklist](MAP.md#open-acceptance-checklist)
  records gaps found by comparing the mounted Rust routes with Blood
  dispatch and previous E2E verification. The
  [wave briefs](briefs/host-visibility/README.md) cover Mission/proposal inventory,
  Worker attempt history and blockers, Worker integration receipts,
  and runtime/model capability inventory.
- Typed translation ran via Forge using the extracted Rust Work Slice
  ID predicate in `.scratch/blood-rewrite/host-visibility/rules.rs`.
  `ba.py translate ... --rustc` emitted one body with zero blocked
  functions or diagnostics. The generated package passed `blood check`.
  The in-place predicate uses the same length and ASCII rules. No
  standalone runtime comparisons were run by the translator.
- The in-place starter passed `blood check`. The parent prepared
  `tests/host_inspection.py` to compare empty collection/model replies
  with Rust and inspect real Worker attempts and receipts after
  restarting a completed Blood Mission. The baseline test reached
  the expected gap, HTTP-style 404 for the Blood Mission collection
  carried over Iroh.
- The Worker integration receipt handler is connected to Iroh. It reads
  current Blood integration receipts and the Rust `wi_current` view.
  The projection excludes failed or interrupted Worker attempts that
  never reached integration, matching the Rust view's completed-attempt
  requirement. The isolated package passed `blood check` after wiring,
  and all five focused inventory and route tests passed after the
  projection correction.
- The headless `tests/host_inspection.py` run passed against a rebuilt
  Blood library. It compared empty collections and a disposable Pi
  model profile against Rust, completed a three-slice Blood delivery
  with fake ACP, then read its board card, attempts, blockers and
  exact integration receipts after restart. It also compared full
  board, proposal, blocker and integration collections from matching
  disposable copies of a Rust-written snapshot. The board now uses
  the persisted Blood lifecycle for Blood-managed deliveries.
- The shared package passed `blood check` and all 505 tests in
  `blood test`. `git diff --check` passed.
- The Worker attempt handoff confirmed three focused route tests
  and a clean lane lint. Its files and the parent Iroh dispatch
  are present in `fceb3b99`.
- Remaining parity includes the Pi profile's same-user ownership
  check and proposal/Leader fields that the existing Blood write
  contracts do not store. These have explicit checklist entries.

## Mission commands and revision evidence

- The [wave briefs](briefs/mission-commands/README.md) start from
  inspection commit `fceb3b99`. The four lanes cover structured
  proposal input and revision, Specification references, Build
  preview, and Worker integration retry.
- The Forge-backed `ba.py --rustc` run translated two Git reference
  predicates with zero blocked bodies and zero diagnostics. The
  generated package and the adapted, in-place starter passed
  `blood check`.
- Four Pi DeepSeek lanes were dispatched. The parent added a
  headless Mission delivery harness with a pre-Build checkpoint
  and a restart checkpoint for revision history and preview reads.
  Against the inspection-wave binary it reached approved
  Specification and reproduced the missing revision endpoint
  (`404 unknown_request`).
- The four handlers are connected to Iroh. Reylo generated and
  applied the integration-retry receipt migration on a disposable
  upgrade database. All 14 Forge Host migration tests passed and
  the Iroh probe rebuilt with the new migration.
- Both focused integration-retry tests passed with parent dispatch
  in an isolated package. A fresh failure can be retried on the
  same attempt using a new request ID, while an older request ID
  replays its own receipt. Tests cover a changed ref and stale
  attempt without repeated Git effects.
- The first shared focused run passed 12 of 13 tests. The
  Specification reference wire test returned a JSON decode error
  and was sent back to its lane owner.
- The parent rebuilt the Blood library and ran the headless Mission
  Commands scenario. It passed on rerun, including reviewed Build
  preview, Specification revision reads after restart, stale retry
  refusal and structured proposal create/revise/replay. An earlier
  run returned `store_unavailable` on the Build preview read. The
  preview lane is checking its SQLite busy handling before commit.
- The proposal handoff reported four focused tests and nine
  approval/inventory regression tests in an isolated checkout.
  Structured create/revise preserves evidence and reviewed Project
  pins. Structured approval is a separate open port item, including
  effective Leader selection, permission mode and attempt creation.
- After the preview read started using the shared SQLite opener,
  the shared package passed `blood check` and a ten-test focused
  run including the previously failing Specification reference
  test. Headless Mission Commands also passed with an exact
  origin-filtered proposal collection assertion. Earlier runs
  observed intermittent Merge and Plan storage errors. The new
  Plan completion poll has a deadline and retries only the known
  transient read response.
- The integrated package passed all 521 Blood tests. The Mission
  Commands wave is verified for the new routes, with structured
  approval and retry of Rust-owned integrations still tracked.
- The final lane handoffs match the committed revision. The failing
  reference fixture needed a Git `PATH` in the test environment.
  Markdown-only Specification saves still need to inherit references
  and check snapshots, now tracked in the port map.
- Full Toolkit parity takes priority for the next wave. The
  [Toolkit checklist](MAP.md#open-acceptance-checklist) now names
  the Rust tool families and the role, dispatch and recovery
  acceptance needed to close them.

## Toolkit parity

- The [wave briefs](briefs/toolkit-parity/README.md) start from
  Mission Commands commit `e8c4ed8e` and identify the first four
  lanes. The port map tracks the remaining Toolkit families.
- The Forge-backed `ba.py --rustc` run emitted the discovery
  selector with zero blocked functions and diagnostics. The
  generated package and the in-place starter passed `blood check`.
- All four lanes were dispatched to Pi DeepSeek. The parent runs
  the headless Toolkit baseline and integrated acceptance.
- The pre-wave `plan_to_delivery.py --toolkits` baseline passed
  with the Mission Commands library. It reached Merge and restart
  with fake ACP and verified script cleanup and pinned skill receipts.
- An isolated build with live discovery integration passed the
  eight catalog/discovery tests and the Toolkit E2E. The fake
  Worker searches its grant, uses `tool_call` to read an allowed
  file and receives a refusal for an ungranted Specify tool before
  the delivery completes. Full declaration metadata is still open.
- The Code Mode artifact read route is wired using the
  descriptor-relative reader. The lane's five focused tests
  passed. The isolated public Iroh scenario used the shared
  Rust schema and verified byte-bounded UTF-8 slicing after
  restart, missing artifacts, malformed queries, and linked-file
  refusal. Blood-owned overflow
  artifact creation remains part of the turn supervision port.
- The Git evidence lane passed three focused tests covering pinned
  and live Worktrees. The parent mounted the tools on the Full
  Access Worker dispatcher, where each call rechecks the current
  generation and Project authority. The rebuilt shared package
  passed the artifact and Toolkit Iroh scenarios together. A fake
  ACP Worker read Git status in its own Worktree and was refused
  access to the other Project. Pinned role bindings remain open.
- Workspace scan is live for Full Access Workers. The fake ACP
  scenario exercised raw line pagination, ls, find, grep and
  cross-Project refusal before Merge. All 536 Blood tests passed,
  and the rebuilt shared library passed both Toolkit Iroh and
  Code Mode artifact acceptance. Hashline reads, full Rust regex
  behavior and the remaining role bindings stay in the port map.

## Toolkit runtime and persistence

- The [wave briefs](briefs/toolkit-runtime/README.md) start from
  Toolkit commit `f3c59d10`. Four Pi DeepSeek lanes are dispatched
  for approvals, overflow publication, scoped Bash and CodeDB.
- Forge-backed `ba.py --rustc` emitted one approval mode predicate
  with zero blocked functions and diagnostics. The generated
  package and in-place predicate passed `blood check`.
- The scoped Bash lane reports five focused tests in an isolated
  package. Live launch remains open pending descriptor-pinned mounts,
  link preflight and approval integration. The current implementation
  uses path binds and does not yet implement saved Bash output.
- The overflow lane reports four focused publication tests. Full Access
  Worker Code Mode now stages successful oversized results in a
  receipt transaction and returns the artifact ID. The isolated Toolkit
  E2E passed. A fake ACP Worker published a 48,002-byte JSON result,
  and the Iroh reader returned its exact tail after restart. The
  persisted receipt matched the Worker Mission and attempt.
- The combined Bash and overflow tests passed all nine cases. At that
  point the shared native build was blocked by an in-progress CodeDB
  syntax error, so overflow E2E ran against an isolated build.
- The Code Mode decision route and lease retirement are wired into
  Iroh. Forge passed all 14 Host migration tests, and Blood passed
  `blood check` and all five focused approval service tests. The
  `toolkit_approvals.py` scenario used the migrated Rust schema with
  disposable seeded receipts and verified approval, conflicting replay,
  and pending lease retirement after restart. Live ticket creation,
  session grants and permission mode changes still need runtime wiring.
- CodeDB now has a closed operation registry, discovery metadata,
  bounded local-only arguments, grant and Git pin checks, and a backend
  interface. Its eight focused tests cover dispatch with a fake backend,
  pinned and live Worktrees, stale scope, foreign Projects and the
  unindexed response. The real scanner and its role bindings remain open.
- The integrated revision passed `fmt-check`, `build-host`, `blood check`
  and all 558 Blood tests. The rebuilt library passed `toolkit_approvals.py`,
  `toolkit_artifacts.py` and `plan_to_delivery.py --toolkits` over Iroh.
  Approval decisions preserved an inherited Rust receipt. Overflow
  publication rechecks Worker cancellation and generation under the
  write lock, and the Toolkit scenario verified the artifact after restart.

## Live Toolkit bindings

- The [wave briefs](briefs/toolkit-live/README.md) start from
  `48424b07` and prepare Bash confinement, saved Bash output, live
  approval admission and the scoped CodeDB scanner. The parent owns
  Worker grants, Iroh wiring and fake ACP acceptance.
- Forge-backed `ba.py --rustc` translated the Bash output ID validator
  with one generated body, zero blocked functions and no diagnostics.
  The generated package, in-place validator and shared service contracts
  passed `blood check`.
- Four Pi DeepSeek lanes were dispatched. The Full Access Worker CodeDB
  grant adapter checks the active attempt and authorized Project before
  resolving the Worktree. It passed `blood check` and awaits the scanner
  backend before the tool is advertised. The pinned bubblewrap launcher
  ran a local smoke command with a separate namespace.
- The wave skill and shared handoff now require a visible implementation
  draft in the target module before dispatch. The generator comparison
  covered 226 Bash ID inputs and all nine permission-mode pairs, and the
  proposed drafts may retain TODOs. Raw packages and reports stay in scratch.
- The CodeDB worker delivered the projection and bounded scanner protocol.
  The parent wired Full Access Worker dispatch and a packaged Bubblewrap
  launch with a read-only projection and private index directory. The real
  scanner smoke reached MCP startup inside the namespace, and all four
  focused backend tests passed in an isolated copy. Rust's separate
  seccomp syscall policy and the remaining pinned-role bindings are open.
- `plan_to_delivery.py --toolkits` passed over Iroh against the isolated
  library. Fake ACP queried a real symbol in the assigned Worktree and
  was refused a query against the other Project. The runtime returns
  scanner text in the Rust-compatible `text` field, and the scenario
  reached Merge and restart with the existing Toolkit checks.
- Live approval admission now stages the durable card, waits through an
  injected lifecycle, and checks cancellation and current generation before
  returning. Action identity includes Project and target, session grants are
  scoped to Mission/scope/session/mode/Project/target/action and cleared on
  mode change or recovery, and a switched mode is reported only after the
  Host authority persisted it. The decision now passes its SQLite
  transaction to `ApprovalAuthority.persist_mode`. A refusal rolls back
  both the authority write and the receipt. The receipt-only entry point
  refuses mode switches. All nine focused approval, admission and wire
  tests passed, including a refused authority that attempts a write and
  an invalid session action that leaves the ticket pending. The public
  route still needs the production mode authority and live waiters.
- Bash now verifies Worktree and cwd identities, rejects hard-linked
  files and mounts a sanitized read-only Git view. A launcher subprocess
  reopens only the selected descriptors for Bubblewrap while the Host's
  originals stay close-on-exec. All eight Bash tests passed, including
  real launches, isolated writes, Git status, timeout and cancellation.
  Worker dispatch still needs saved output and approval integration.
- The shared package passed `blood check` and all 569 Blood tests. The
  rebuilt shared library also passed `toolkit_approvals.py` and
  `plan_to_delivery.py --toolkits` over Iroh.
- The parent took over the saved Bash output lane. The Blood store now
  reserves a receipt in the shared schema, appends at the committed offset,
  caps the private spool at 2 MiB, and settles or recovers interrupted output.
  Replay requires the Host-issued scope and directory identities plus the
  original spool inode. `blood check` and the focused store test passed.
  The test covers reopen, changed cwd identity, interrupted output, and
  spool replacement refusal. Iroh startup now recovers pending Bash
  receipts before serving requests. The restart fixture verified that a
  valid receipt becomes interrupted, an uncommitted tail is removed, and
  committed output survives. The same restart discards a writing receipt
  whose spool is missing. The focused store test, Forge build, and full
  Toolkit Iroh scenario passed. Handling replaced spools during startup
  remains open.
- The Bash runner now streams command output to the saved receipt and
  keeps a separate bounded head-and-tail preview. All ten focused Bash
  launcher and spool tests passed. A real Bubblewrap command produced
  50,005 bytes across stdout and stderr, and the store returned the full
  stream while the preview retained its ending. The same test now feeds
  the saved stream into a second confined Bash command as read-only stdin,
  verifies the filter can see all 50,005 bytes, and rereads the original
  output ID afterward.
- Full Access Workers now dispatch scoped Bash commands and optional
  filters. The Host gives each script a run ID and assigns call ordinals
  independently of the helper's reused wire ID. The Toolkit Iroh E2E
  exercised two Bash calls in one fake ACP script, distinct output IDs,
  and filtering the first command. All 571 Blood tests passed at that point.
- Full Access Worker replay now accepts an output ID with an optional
  filter. The Host resolves the saved cwd under the current Worktree and
  matches receipt and directory identities before reading. The rebuilt
  library passed ten focused Bash tests and the Toolkit Iroh E2E. Fake ACP
  replayed from a later script in the same attempt, filtered the same
  output ID, and saw a refusal for both a cwd override and a different
  attempt. The other Bash roles and Restricted Worker approval remain open.
- The integrated milestone passed all 571 Blood tests. The rebuilt library
  passed both the approval and Bash recovery scenario and the full Toolkit
  Plan-to-Merge scenario over Iroh. Restricted Worker admission, production
  mode changes, Bash bindings for the remaining roles, and pinned-role
  CodeDB acceptance stay on the port map.

## Approval lifecycle and role bindings

- SQLite approval polling now stops when a turn is cancelled or its
  generation changes. The admission test cancels during polling and
  verifies that the pending card is retired and the script pause cleared.
- Mission permission-mode updates now invalidate session grants in the
  mode write transaction. Tests cover a same-mode write, a switch away
  and back, and isolation between Missions. `blood check` and all nine
  focused admission and permission tests passed.
- The rebuilt library passed the approval and Bash recovery Iroh
  scenario and `plan_to_delivery.py --restricted-single`. That scenario
  verifies the existing structured-edit consent and restart path. Bash
  admission for Restricted Workers and production mode-switch wiring
  remain open.

- The [Leader tools and subagent wave](briefs/leader-subagents/README.md)
  has four in-place starters and worker briefs. The starter package
  passed `blood check --all-errors`. The Plan Exploration fixture now
  has pending General and Explore acceptance checks through fake ACP
  and Iroh, including durable child receipts after restart. Worker
  implementation and integration are in progress.
  The journal lane passed six focused tests in an isolated package. The
  Host now calls child recovery during startup. The headless fixture
  seeds an abandoned running child and checks its interruption beside
  the retained terminal receipts. Shared checks are pending sibling lane
  integration. Recovery does not yet resume a child from a provider
  witness or create the replacement attempt.
  The dispatch lane passed twelve focused fake ACP tests in an isolated
  package. The shared library and Forge Iroh probe built, and
  `plan_exploration.py` passed with disposable data and fake ACP. It
  exercises Captain observation, General and Explore foreground
  dispatch, a pinned child read, denial of a foreign Project, completed
  receipts retained across restart and interruption of an abandoned
  receipt. The first Iroh run exposed Vibe's single-active-run rule.
  Captain now starts a separate Vibe adapter for each child. Background
  scheduling, child web fetch wiring, and Leader dispatch remain open.
  The coordination lane passed nine focused tests for status, messaging,
  work slice management, checklists and report replay with a fake
  checkpoint. Its Leader/Worker dispatch is still pending a Host
  worktree seal and takeover completion.
  The shared checkout passed `blood check --all-errors` and all 32
  combined journal, dispatch, observation and coordination tests.

- The [live runtime follow-up](briefs/leader-subagents/live-runtime.md)
  is in progress. The checkpoint starter passed its raw Git mode test.
  The background scheduler reads the current admitted Explore attempt
  from the durable journal. A scheduler that loses the claim no longer
  settles another scheduler's attempt. The shared package check and
  20 combined journal and dispatch tests passed, including duplicate
  scheduler and queue eligibility coverage. The Captain grant builder
  uses the saved Exploration commit after the provider turn returns.
  All five exploration pin tests passed, including reopening the saved
  commit after HEAD advances and refusing a missing object. Captain now
  restores and runs queued children on a dedicated Host thread.
  E2E Plan Exploration passed with a fake ACP child held until the
  Captain turn completed, duplicate submission returning the same child
  identity, a read of the saved pin, and the completed receipt retained
  over restart. The shared build, Forge Iroh probe build, and 28 focused
  journal, dispatch, job restore and Worker checkpoint tests passed.
  A separate startup test passed for retaining an admitted child of a
  completed Captain and interrupting the same child after it was claimed.
  Checkpoint snapshots have an immutable Git witness and preserve the
  detached worktree's HEAD and real index. Live Worker completion,
  Leader takeover, background dispatch for Leader, Explore web fetch,
  and provider-witness resume remain open.

- The Explore web fetch lane passed four focused tests in a disposable
  package. Foreground and background Captain paths now install the
  Explore dispatcher over the pinned Project tools. The expanded Iroh
  fixture uses a local web helper and checks clipping, full artifact
  readback, and the child, attempt and script recorded in its receipt.
  Fixture syntax and patch checks passed. Combined build and E2E are
  pending after the other runtime lanes release the shared build slot.
  The live Leader lane reported eight focused tests passing for role
  routing, stale turns, coordination and replay. The production
  takeover checkpoint now has its own layer, revalidating the live
  Leader and fenced takeover before saving a generation-specific Git
  witness. Shared checks and public takeover acceptance are pending.
  The shared package check passed after fixing error mapping in the
  takeover layer. The combined focused run passed 21 of 22 tests.
  The first Witness candidate observation test failed with a SQLite
  fixture error. The lane corrected the fixture and reported all eight
  witness recovery tests passing. A real provider proof adapter and
  the public recovery route are still open. Worker code adds the
  completion fence outside
  Bash and web dispatch. The delegated result could not be retrieved
  because T3 returned ENOSPC. Production verification is in progress.
  The shared library rebuilt, and the Plan Exploration Iroh scenario
  passed for both foreground and background web fetch, including public
  artifact readback and the persisted child, attempt and script binding.
  The first fixture runs exceeded the ten-second subscription wait.
  The combined exploration scenario now allows 35 seconds for the
  event without changing the Host's 30-second turn budget.
  The shared rerun passed all 22 focused tests after the witness
  fixture correction. The first Plan-to-Delivery toolkit run reached
  the Worker deadline before checkpoint. The runtime now checks each
  effect once at the outer call fence. Canonical edit and web
  assertions run on the desktop slice so the API slice has time for
  its remaining checks within the same deadline.
  Subsequent runs still found runtime timing gaps. The toolkit retry
  reached the Worker deadline during patch checks, so the fixture now
  runs hashline recovery and patch operations on the desktop slice
  as well. Restricted Single reached an expired patch consent after
  the preceding approvals. Its full run remains unverified.
  The Worker call fence now caches the completion lookup for one
  script and refreshes it immediately after `worker.complete`.
  The live generation check still runs on each call. The package check
  passed and the focused Worker test and Iroh rerun are in progress.
  The Worker provider loop now follows Rust's rolling 55-second idle
  timeout and 8,192-frame limit, with a bounded window for each script.
  Restricted Single passed over Iroh after a crash and Resume All,
  including fresh structured-edit, patch and Bash approvals through Merge.
  The toolkit run integrated all three slices and entered Verify before
  reaching the fixture's 45-second pipeline wait. The toolkit fixture now
  allows 100 seconds for Build and Verify together. The Host's Verify
  timeout is unchanged.
  The retained toolkit rerun passed with CodeDB enabled, including scoped
  Worker scripts, one completion report and Git witness, post-completion
  write refusal, candidate-pinned Verify, Merge and restart replay.
  The final shared package check and all 24 focused Worker, Leader,
  Explore and witness tests passed.
- The [workspace recovery wave](briefs/workspace-recovery/request-journal.md)
  starts from `aad4c269`. Four Pi DeepSeek lanes cover the shared request
  journal, Leader background authority, the subagent receipt transaction
  and Pi identity proof validation. Each starter is in its target
  module. The typed generator emitted the role-scoped Pi stamp helper
  with no blocked functions. No native Pi launch or recovery acceptance
  has been verified.
  The first headless Leader takeover test found that submitting a
  normal turn in Build returned `wrong_phase`. The admission fix stores
  the Build selected during submission and rechecks it before granting
  live tools. The next run also found that the first orchestration
  status read assumed the takeover table had been created. Status now
  handles a fresh store, and takeover publishes the diff from the sealed
  commit. Package check, all three focused Leader tests and the headless
  `--leader-takeover` scenario passed. The fixture checks populated
  observation, the frozen edit, exact replay and Integration. Live
  Leader edits through a takeover mount remain open.
  A cold Blood 0.0.23 build after clearing the global Blood cache
  measured 34 MiB after dependency fetch, 216 MiB after the package
  check, 825 MiB after the shared library build, and 1.3 GiB after 32
  focused tests passed. The rebuilt library also passed the Leader
  takeover Iroh scenario with no further change at that measurement
  precision. The previous cache held 61 GiB across 162 workspace
  buckets and the shared object store. A prune dry run would have
  reclaimed only 123.5 MiB.
  Build Leader admission now exposes `subagent.run` through the live
  coordinator. Background Explore reconstructs the Project pin from the
  saved Build graph when an older Mission member has no commit in its
  row. The headless takeover scenario passed with a fake background
  child completing after the Leader turn settled, reading the assigned
  pin and refusing a read of another Project. The Specify-phase
  subagent grant remains open. The final package check and all 37
  focused journal, background, receipt and proof tests passed,
  including retention of the admitted child of a completed Leader on
  startup. The Captain Plan Exploration Iroh regression passed with the
  shared scheduler.
  The shared workspace recovery wire validates and canonicalizes the
  target set. Recovery receipts commit with subagent replacement and
  preserve the old attempt identity. Pi proof validation has a typed
  resolver seam and deterministic tests. The production native Pi
  resolver, role callbacks, live workspace recovery route and successor
  wake remain open.
  The first four role briefs cover Captain, Leader, Worker and Verify.
  The in-place discovery starters use the Rust candidate queries and the
  shared journal tests passed all eight cases before callback integration.
  Verify now also evaluates parked and stale reviews and writes its receipt
  under the same writer transaction as the current-review check. The parked
  and stale selectors were exercised against the Rust SQL schema. The
  native Verify continuation and public Iroh integration remain open.
  The combined package compiled, and all four Captain callback tests
  passed. The first combined run had 15 passes and seven failures across
  Leader, Worker, and Verify. Onboarding and Subagent discovery starters
  were checked against the reference schema before their callback handoff.
  Onboarding covered six persisted states, including stopped sessions,
  a restart notice, a null recovery record and the fallback title.
  The Leader callback then passed five focused tests after its fixture
  was corrected. Onboarding now checks the saved session, effects and
  provider proof before committing blocked or stale receipts. Its native
  launch and seal capture remain open. Both Iroh workspace recovery routes
  use the SQLite composition for the six callback scopes. Assessment still
  needs its registered owner. The Subagent worker timed out and the parent
  corrected the remaining compiler errors. The Worker port replaced
  correlated Rust subqueries unsupported by bsqlite.
  The package check and all 30 focused recovery tests passed. The rebuilt
  Blood library passed the headless HTTP/Iroh comparison on a disposable
  reference database. It matched Onboarding discovery, the blocked Onboarding
  and stale Leader receipts, and the changed-target conflict. Restarted Iroh
  replayed the exact receipt with reordered targets. Production successor
  launch and wake remain open.
  The [Leader and Pi follow-up](briefs/leader-pi-runtime/pi-profile.md)
  prepares executable and model-profile identity resolution, the fenced
  takeover mount, and Specify-phase child pins. The typed model parser
  translated one function with zero blocked bodies. In-place starters
  passed the package check before dispatch. The headless fixture now
  exercises a Specify child and checks the committed Leader edit.
  Package check and all 37 focused tests passed. Both Rust reference
  binaries were rebuilt via Forge with two jobs after their temporary
  paths disappeared. The headless Leader takeover scenario passed over
  Iroh, including Specify Explore, a Full Access edit, mount refusal
  before admission and after completion, checkpoint replay and
  background Explore. The local Pi identity resolver was verified with
  synthetic executable, probe and credential fixtures. Native Pi launch,
  provider-witness resume, and Leader Ask for Approval writes remain open.
- Bash startup recovery now drops a writing receipt when its spool
  identity has changed. It preserves the replacement file. Lock or I/O
  failures remain recovery errors and preserve the receipt. `blood check`,
  both focused spool tests and the Iroh restart scenario passed, including
  the same-path replacement case. Orphan spool cleanup remains open.
- The Restricted Bash wave has an in-place action identity draft and a
  [worker brief](briefs/restricted-bash/README.md). `blood check` passed
  before dispatch. The headless fixture now expects one denied shell
  command and one explicitly approved command, and checks the Worktree
  before each decision. Runtime implementation and Iroh acceptance are
  pending.

## Parallel Host parity

- Specification reference inheritance, Verify CodeDB pinned to the delivery
  candidate, and retry of a failed Integration inherited from Rust have
  in-place implementation drafts. The three drafts passed `blood check`
  before dispatch. Pi DeepSeek is working on these lanes in parallel with
  Restricted Bash. Parent integration and headless acceptance are pending.
- The [Pi config ownership lane](briefs/parallel-host-parity/pi-config.md)
  now enforces Rust's effective owner, type, mode and size checks on the
  same descriptor used for reading. The parent integrated the Libc effect,
  ran `blood check` and the combined 20 focused tests, and passed
  `host_inspection.py` over Iroh. The latter checked public inventory for
  an owned profile, a group-writable profile and a symlinked profile.
- Restricted Bash now binds approvals to the Worktree and cwd identities,
  command, filter, output ID and timeout. It executes with the same pinned
  authorization used for admission. The parent repeated `blood check` and all
  17 focused tests on the isolated lane, rebuilt its library, and passed
  `plan_to_delivery.py --restricted-single` with fake ACP and disposable Git
  repositories. The first Full Access run timed out in the setup tool script
  before reaching Bash. A later run reached Bash and its second call ran
  out of the shared three-second script budget. Bash-enabled Worker grants
  now use the Rust shell default bounded by the remaining Worker turn.
  After rebuilding, `plan_to_delivery.py --restricted-single` and
  `plan_to_delivery.py --toolkits` both passed over Iroh. Full role timeout
  parity remains on the map.
- The [Skills catalog lane](briefs/parallel-host-parity/skills-catalog.md)
  has a checked in-place request validation draft for the public routes and
  has been dispatched.
- Specification inheritance passed 23 worker tests. The
  [plain-save parity brief](briefs/parallel-host-parity/specification-save-parity.md)
  now validates deliverables against the inherited reference snapshot, maps
  deliverable and check-snapshot refusals onto the Rust wire codes, and keeps
  legacy evidence-table compatibility. In an isolated package the five
  controls tests, nine validation tests, and `blood check` passed; parent
  Iroh acceptance remains pending.
- The multi-Project Verify reviewer now has a read-only CodeDB grant for
  the exact combined candidates. The worker passed 16 checks. The integrated
  fake ACP Toolkit scenario passed with the reviewer resolving a pinned
  symbol in both Projects. Single-Project reviewer binding is in progress
  separately.
- Legacy Integration retry passed a single-slice adoption test, including
  `legacy_integration_retry.py` over Iroh with the original attempt, one Git
  publication and exact replay after restart. A Build with additional deliverables
  requires preserving all siblings, so the current draft refuses it before
  adoption. The graph adoption worker owns the remaining behavior.
- The legacy-form Specification save now rejects unknown evidence, retains
  the immediate prior references, and returns typed snapshot errors.
  `blood check` and 19 focused tests passed. `specification_save.py` passed
  over Iroh, covering exact replay, historical evidence and explicit clearing.
  The canonical Rust editor request and Leader worktree capture are assigned
  in the [editor contract brief](briefs/parallel-host-parity/specification-editor-contract.md).
- Skills Catalog now serves list, query, source index and source detail over
  Iroh. The transport uses curl for one HTTPS exchange and passes the bearer
  header over stdin. `blood check`, all eight focused tests and
  `skills_catalog.py` passed with disposable upstream and secret-store
  commands. This covered enrollment, rate limits, restart and token refresh.
  The packaged wrapper includes curl and libsecret. Live upstream acceptance
  and the Project skill inventory remain open.
- Single-Project Verify now grants read-only CodeDB against the combined
  candidate selected by delivery. `blood check`, 15 focused Verify tests,
  and the focused Specify-to-Merge Iroh scenario passed. Fake ACP found a
  symbol added by the Worker while the registered checkout stayed at its
  earlier commit. The workspace diff dispatcher now falls through to the
  single-Project delivery snapshot when the workspace Build lookup misses.
- Code Mode deadline parity has a checked in-place policy draft and a
  [worker brief](briefs/parallel-host-parity/codemode-timeouts.md). It is
  in progress alongside canonical Specification and Integration adoption.
- Managed Skills compatibility is assigned in the [API brief](briefs/parallel-host-parity/skill-management.md).
  The canonical install path has a checked in-place draft.
- The broader `projects_parity.py` suite passed after correcting the
  Onboarding fixture to inspect the patch in `unstaged.entries`. Both Hosts
  stage the review with a temporary index, leaving the Worktree index empty.
- Legacy Integration retry now adopts the full eligible Rust Build, keeping
  dependency order, Project pins, terminal attempts and prior Integration
  receipts. `blood check` and the combined 24 focused tests passed. Both
  single-slice and two-Project `legacy_integration_retry.py` scenarios passed
  via Iroh, preserving the sibling receipt and commit and replaying after
  restart. Builds with active siblings still refuse adoption before writing.
- Plan and Mission composer permission preferences have checked starters and
  are assigned in the [Plan brief](briefs/parallel-host-parity/plan-permission.md)
  and [Mission brief](briefs/parallel-host-parity/mission-permission.md).
- Code Mode now accepts optional ACP script timeouts, including Rust's null
  default, and clamps them to the role and remaining Host turn budget.
  `blood check`, 19 focused tests and `plan_to_delivery.py --toolkits` passed.
  The headless Worker exercised a valid timeout and a negative timeout
  refusal. One earlier run stopped on a skill read `store_unavailable`.
  The retry passed with the same binary. Additional roles remain on the map.
- Managed Skills now accepts the Rust install and enablement request shapes,
  with one atomic install outcome deciding creation versus replay. The
  existing publish, revision-aware enablement and install alias remain
  supported. `blood check`, 17 focused tests, and both Catalog and Managed
  Skills Iroh scenarios passed with disposable sources. `plan_exploration.py`
  also passed with the existing install alias and legacy adoption. The list includes
  Blood revision and role fields alongside the Rust fields. Legacy records
  without readable skill files stay read-only, and live Project skill
  inventory remains open.
- Mission Explore Report attachment pins the completed Captain attempt in
  the same transaction as the limit check. Blood package check, four focused
  tests, and [HTTP/Iroh parity](../../apps/host-blood/tests/mission_explore_reports.py)
  passed on a disposable migrated database, including Project scope refusal,
  the eight-report limit and replay after a newer attempt and restart. The
  Rust Worker observation tooling that consumes these pins remains tracked
  in the Toolkit audit.
- Plan composer preference now reads and writes the shared Captain singleton
  through Iroh. `blood check`, four focused tests, and the Plan-only
  preference scenario passed against Rust HTTP and Blood Iroh, including
  strict input, exact repeat writes and restart persistence. Mission
  preference acceptance is still pending.
- Canonical Mission proposal approval and Leader retry enqueue the matching
  Specify kickoff and project its durable attempt through Mission detail.
  Approval replay checks the saved review before validating mutable inputs.
  Package check and 37 focused tests passed. The
  [headless acceptance](../../apps/host-blood/tests/mission_leader_approval.py)
  ran over separate Iroh processes and fake ACP. It verified approval, a
  failed kickoff, successful retry with a new attempt, stale refusal and both
  replays after restart. The full proposal evidence matrix remains open.
- Canonical Specification editor saves preserve Project appendices, inherit
  omitted Deliverables, and reject unknown evidence atomically. Leader
  promotion captures worktree check bytes from reserved Rust worktrees and
  verified Blood-native Specify drafts. Capture failure now settles the turn
  as failed without publishing a revision. `blood check`, 42 focused tests,
  and `specification_save.py` passed, including editor replay, exact snapshot
  bytes after restart and refusal of a missing Leader check.
- Mission composer permission writes now update the Mission override and
  the existing Build's mode atomically, and retire saved session grants.
  Mission detail and Worker admission read the effective mode. `blood check`,
  13 parent-run focused tests, and `permission_preferences.py` passed over
  Iroh. Live mode changes for pending approvals and active leases remain open.
- Single-Project Build preview and approval verify the captured draft check
  before freezing its digest. Verify runs the frozen bytes against the combined
  candidate and rejects a mismatched digest. Package check and 44 focused
  tests passed. `projects_parity.py --native-check` passed over Iroh using
  real Git, SQLite, the sandbox and fake ACP. It refused changed draft bytes
  before authorization and used the frozen snapshot after restart. The
  pinned-base Specify-to-Verify scenario also passed. The graph Build entry
  point remains open for this check source.

## Toolkit source audit

- Compared the Rust and Blood toolkit trees and production role dispatch.
  The [audit](TOOLKIT-PARITY.md) records contract differences, gaps in callable
  tools, and the scope of existing runtime evidence. Anchored read and
  `hashline_edit` are missing from Blood's callable surface. Full Toolkit
  parity stays open. No runtime verification was added in this audit.

## Toolkit workspace and tool requests

- Integrated [the Toolkit wave](briefs/workspace-hashline/README.md) through
  Worker dispatch. Anchored reads issue a session tag. Single-file hashline
  edits use that tag and persist only after a successful edit and, in Ask For
  Approval mode, a consumed approval. Worker skill list/name reads use the
  pinned revision, and Full Access Workers accept `script.manage` with the
  Project inferred from the grant.
- `blood check`, 102 focused tests, and the shared library build passed.
  `plan_to_delivery.py --toolkits` verified Full Access edit, invalid and
  stale tag refusals, canonical script status and pinned skill reads over
  Iroh. `--restricted-single` verified the file stays unchanged until the
  hashline approval, then covered merge after a crash and resume. Fixed a
  Specify promotion regression where a multi-Project pinned-base check kept
  the turn from settling. The [audit](TOOLKIT-PARITY.md) records remaining
  engine behavior and role gaps.

- The [Toolkit contracts wave](briefs/toolkit-contracts/README.md) added
  stale-anchor recovery, unseen-line and no-op diagnostics, canonical exact
  edits and canonical writes. `blood check`, 52 focused tests and the
  shared library build passed on the integrated source snapshot.
  `plan_to_delivery.py --toolkits` passed with canonical edit/write, an
  edit that followed a shifted anchor, and the third-repeat no-op message.
  `--restricted-single` passed with a no-op refusal before permission
  admission, exact approvals for valid edits and writes, crash recovery
  and Merge. Project selector parity and some unified diff tie-breaks
  remain open.

- The [canonical `apply_patch` lane](briefs/canonical-patch/apply-patch.md)
  added Rust request framing, add/update/move/delete, ordered partial effects
  and snapshot invalidation to Worker dispatch. `blood check`, 29 focused
  patch, write and permission tests, and the shared library build passed.
  `plan_to_delivery.py --toolkits` passed over Iroh with fake ACP, including
  diff headers and preservation of an earlier write after a later hunk
  failed. `plan_to_delivery.py --restricted-single` also passed and verified
  the canonical patch has no filesystem effect before consent. Repeated-line
  diff tie-breaks and patches above the diff matrix limit remain open.

- The [scan and discovery wave](briefs/scan-discovery/README.md) added
  active-grant Workspace declarations and moved live and pinned grep
  to the same bounded Unicode regex engine. Blood's existing Git tools
  advertise the required Project ID and callable JavaScript bindings.
  The pinned scan tests distinguish committed data from both newer HEAD
  and working-tree contents. `blood check`, 28 focused tests, and the
  shared library build passed. `plan_to_delivery.py --toolkits` passed
  over Iroh with fake ACP. It covered Worker schemas, grant filtering
  and inline-flag grep, and Verify's candidate read, ls, find and grep,
  refusal of foreign or ambiguous Projects, and withholding writes.
  Verify still uses its tool-free fallback when the CodeDB scanner is absent.
  Remaining regex parity
  cases include syntax the Rust parser rejects, engine size limits, Unicode
  table differences, and exact serialized-byte truncation.

- The [Workspace grant wave](briefs/workspace-grants/README.md) is verified.
  The checked starter covers shared Worker scan dispatch, single-Project
  selector matching, regex group-prefix validation, and a Verify scan
  catalog independent of CodeDB. Parent fixtures now exercise both scanner
  configurations, Restricted Worker reads, and canonical Project selectors.
  All four changes are wired into their Host entry points. Restricted
  admission checks a canonical mutation's selector before an approval
  can open, and preserves the previous request encoding when the
  selector is omitted. `blood check`, 88 focused tests, the CodeDB
  discovery JSON regression test, and the shared library build passed.
  `plan_to_delivery.py --toolkits` passed with CodeDB configured after
  fixing malformed JSON in its discovery schema. It also passed with
  `SAKTI_CODEDB_BIN` unset, with Verify scan active and CodeDB absent
  from the grant. `--restricted-single`
  passed with scan calls from fake ACP, scoped Project selectors,
  existing approval counts and crash, resume, and Merge coverage.
  Intermediate runs reported `required_skill_unavailable` before the
  reviewer opened and `integration_unavailable` on a slice before Verify.
  Both scenarios passed on fresh disposable databases without an
  integration or skill change.

- The [web fetch and Bash wave](briefs/web-and-bash/README.md) is
  verified. Four independent lanes cover the native web reader, the Blood
  web tool, Bash filter receipts, and Bash spool recovery. The starter
  Blood package passed `blood check`. The typed web limits port emitted
  two bodies with no TODOs and matched Rust on 64 deterministic samples.
  Parent fixtures cover web discovery, UTF-8 overflow publication,
  and Bash filter failure with replay of the retained output.
  The native helper passed eight Forge tests for framing, rendering,
  redirects, retry and timeout handling, compression, and private-address
  refusal. The helper binary and Iroh probe built successfully. The
  helper uses direct connections so each request uses the address checked
  by the Host's network policy. Blood dispatch advertises `web_fetch` to
  Workers when the helper is configured, with overflow scoped to the
  Worker turn and script. The integrated Blood package passed `blood check`,
  eleven focused tests and the shared library build. The Iroh
  `--toolkits` scenario passed with web discovery, UTF-8 clipping and
  public overflow readback. The Iroh `--restricted-single` scenario passed
  with web reads in the Restricted Worker and the existing approval and
  resume checks. Both scenarios used a configured fake web helper.
  The combined changes passed `blood check --all-errors` and 22 focused
  Blood tests. Bash now reaps an evicted spool after its receipt deletion
  commits, and startup removes orphaned output and reconciles interrupted
  writers. The test rerun corrected the orphan filename suffix and
  synchronized the filter fixtures' permission mode with the persisted mode.
  Both Iroh scenarios passed again after rebuilding the combined changes.
  The Nix package derivation evaluated successfully.
  Rust's run-long writer lock, settled spool permissions, and explicit
  capture-failure status remain open.

- The [Code Mode durability wave](briefs/codemode-durability/README.md)
  is verified for the integrated Blood Host flows. Scripts now admit a
  scoped receipt before helper launch. Terminal settlement, successful
  store deltas, and final-result overflow publication share a writer
  transaction. Startup closes stale approval leases and running script
  receipts. The provider bridge clamps requested deadlines against role
  limits and the remaining monotonic turn budget. The `ba.py --rustc`
  draft emitted one deadline body with zero TODOs. Numeric ABI verification
  skipped its optional argument. `blood check --all-errors`, 46 focused
  Blood tests, the shared library build, 11 helper tests, the helper build,
  and the Forge Iroh probe build passed.
  Iroh `--toolkits` passed with fake ACP, including same-attempt store
  readback, failed-write rollback, cross-attempt isolation, overflow
  readback and a seeded running receipt interrupted on restart. Iroh
  `--restricted-single` passed with store readback, approvals, crash
  recovery, resumption and Merge. The first combined fixture exhausted
  the Worker turn budget. Grouping tool calls and distributing the Bash
  and CodeDB checks across the existing Worker attempts resolved it
  within the same deadline. Blood currently identifies Worker turns by
  attempt and Verify turns by Build. Rust's operation and review binding,
  streamed console and paused-line receipts, artifact cleanup after an
  interrupted write, and assessment and subagent runtime integration
  remain open.
