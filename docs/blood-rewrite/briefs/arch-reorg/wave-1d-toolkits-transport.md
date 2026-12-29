# Wave 1D — Adopt `host_blood.util` Helpers in `src/toolkits/**`, `src/transport/**`

Read [README.md](README.md) first and follow every rule strictly.

## Owned Paths

- `apps/host-blood/src/toolkits/**`
- `apps/host-blood/src/transport/**`
- Do NOT touch any file outside those two directories.

## Targets

1. **Newline helper (`strip_trailing_newline` → `without_final_newline`):**
   - `src/toolkits/workspace/pinned_scan.blood`: replace all `host_blood.util.strip_trailing_newline` calls with `host_blood.util.without_final_newline`.
2. **Hardened Git guards (`git_guard_base` / `git_guard_offline` / `git_guard_probe`):**
   - `src/toolkits/codemode/codedb_backend.blood` (`cb_git_guards`, line ~985) → `git_guard_offline` + keep all extra flags (`core.excludesFile=/dev/null`, `core.quotePath=false`, `gc.auto=0`, `submodule.recurse=false`, `--literal-pathspecs`, etc.) verbatim!
   - `src/toolkits/workspace/git_evidence.blood` (line ~800 / `core.hooksPath=/dev/null`) → call matching `git_guard_*` + keep every extra flag verbatim (`core.attributesFile=/dev/null`, `core.excludesFile=/dev/null`, `core.quotePath=false`, `--literal-pathspecs`, etc.)!
   - `src/toolkits/workspace/pinned_scan.blood` (line ~393 / `core.hooksPath=/dev/null`) → call matching `git_guard_*` + keep every extra flag verbatim (`core.untrackedCache=false`, `core.splitIndex=false`, `core.attributesFile=/dev/null`, `core.excludesFile=/dev/null`, `core.quotePath=false`, `--literal-pathspecs`, etc.)!
   - `src/transport/missions/specify_subagent_pins.blood` (line ~193) → `git_guard_offline`
   - `src/transport/recovery/workspace_recovery_captain.blood` (line ~535) → check flags, call matching `git_guard_*` + keep extras verbatim
   - `src/transport/recovery/workspace_recovery_leader.blood` (line ~845) → check flags, call matching `git_guard_*` + keep extras verbatim
3. **SHA-256 / hex (`std.enc.hex_32` / `sha256_hex` / `hex_bytes`):**
   - `src/toolkits/codemode/codedb.blood`: `cd_hex_lower` (~510) → `std.enc.hex_32`
   - `src/toolkits/subagents/dispatch.blood`: `hex_lower` (~295) → `std.enc.hex_32`
   - `src/toolkits/worker_observation/cursor.blood`: `cu_hex_lower` (~12) → `host_blood.util.hex_bytes`
   - `src/transport/recovery/workspace_recovery_worker.blood`: `wrc_hex_lower` (~689), `wrc_sha256` (~699)
4. **OID validators (`host_blood.util.is_full_oid` — lowercase 40/64 only!):**
   - `src/toolkits/codemode/codedb.blood`: `cd_full_oid` (~601)
   - `src/toolkits/codemode/codedb_backend.blood`: `cb_full_oid` (~748)
   - `src/transport/recovery/workspace_recovery_leader.blood`: `ldr_valid_oid` (~869)
   - Keep any helper that accepts **uppercase** hex and note it in your handoff!
5. **UUID validators (`valid_uuid` / `valid_uuid_v4_exact` — check case/version strictly!):**
   - `src/toolkits/codemode/codedb.blood`: `cd_uuid4` (~614)
   - `src/toolkits/codemode/approvals.blood`: `approval_uuid` (~317)
   - `src/transport/codemode/conversation_context_wire.blood`: `ctx_uuid` (~332)
   - `src/transport/recovery/workspace_recovery_roles.blood`: `wr_assessment_uuid` (~28)
   - `src/transport/recovery/workspace_recovery_subagent.blood`: `sgr_uuid` (~212)
   - `src/transport/recovery/workspace_recovery_captain.blood`: `cp_uuid` (~139)
   - `src/transport/missions/leader_retry_wire.blood`: `leader_retry_canonical_uuid` (~3)
   - `src/transport/recovery/workspace_recovery_wire.blood`: `recovery_wire_uuid` (~96)
   - `src/transport/recovery/workspace_recovery_worker.blood`: `wrc_canonical_uuid` (~293)
   - `src/transport/missions/mission_inventory_wire.blood`: `inv_canonical_uuid` (~37)
   - `src/transport/missions/explore_report_wire.blood`: `explore_report_canonical_uuid` (~18)
6. **Upward `now_ms()` calls → `host_blood.util.now_ms()`:**
   - Replace every `host_blood.plan.now_ms()` and `host_blood.projects.onboarding.now_ms()` call in `src/transport/**` (`plan_wire`, `plan_exploration_runtime`, `plan_subagent_authority`, `role_web_fetch_runtime`, `integration_retry_wire`, `worker_overflow`, `onboarding_subagents`, `build_runtime`, `lifecycle_runtime`, `multi_runtime`, `leader_background`, `recovery_runtime`) with `host_blood.util.now_ms()`.
   - Run `rg -n "(plan|onboarding)\.now_ms" apps/host-blood/src/{toolkits,transport}/` to catch all occurrences.

## Verification

- `cd apps/host-blood && nix develop ../.. -c blood check --all-errors` → `ok: check`
- Optional single-file probe: `blood test src/toolkits/workspace/__test__/paths_tests.blood`
- `git diff --check` clean
