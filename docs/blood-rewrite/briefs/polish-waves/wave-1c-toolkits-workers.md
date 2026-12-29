# Wave 1C — Toolkits, workers & agents duplicate-function cleanup

Read [README.md](README.md) first.

## Owned Paths (edit ONLY these)

- `apps/host-blood/src/agents/lifecycle/credential_store.blood`
- `apps/host-blood/src/agents/lifecycle/installation.blood`
- `apps/host-blood/src/agents/profiles.blood`
- `apps/host-blood/src/toolkits/codemode/artifact_publish.blood`
- `apps/host-blood/src/toolkits/codemode/approvals.blood`
- `apps/host-blood/src/toolkits/codemode/assessment_recovery.blood`
- `apps/host-blood/src/toolkits/codemode/codedb.blood`
- `apps/host-blood/src/toolkits/subagents/dispatch.blood`
- `apps/host-blood/src/toolkits/subagents/witness_recovery.blood`
- `apps/host-blood/src/toolkits/workspace/bash.blood`
- `apps/host-blood/src/toolkits/workspace/paths.blood` (only if making `under` clean; prefer `host_blood.util.path_under`)
- `apps/host-blood/src/toolkits/workspace/pinned_scan.blood`
- `apps/host-blood/src/workers/capabilities.blood`
- `apps/host-blood/src/workers/chat.blood`
- `apps/host-blood/src/workers/checkpoint.blood`
- `apps/host-blood/src/workers/coordination.blood`
- `apps/host-blood/src/workers/recovery_notice_store.blood`
- `apps/host-blood/src/workers/restricted_launch.blood`
- `apps/host-blood/src/workers/__test__/fixtures.blood`

## Targets

Before deleting any `priv fn`, confirm callers across its namespace directory with `rg -n "\b<name>\b"`.

1. `agents/lifecycle/credential_store.blood:248` `hc_unlink_quiet` & `toolkits/codemode/artifact_publish.blood:241` `unlink_quiet` → `host_blood.util.unlink_quiet`
2. `agents/lifecycle/installation.blood:229` `install_path_within` & `toolkits/subagents/dispatch.blood:313` `path_within` → `host_blood.util.path_within`
3. `agents/profiles.blood:136` `profiles_pi_byte` & `workers/capabilities.blood:469` `pi_valid_byte` → `host_blood.util.is_model_component_byte`
4. `workers/restricted_launch.blood:257` `contains_str` & `workers/__test__/fixtures.blood:122` `wk_has` → `host_blood.util.contains_str`
5. `workers/chat.blood:426` `wc_option_key` & `workers/recovery_notice_store.blood:921` `rn_option_key` → `host_blood.agents.provider_option_key_valid(host_blood.agents.provider_spec(.Vibe), key)`
6. `toolkits/codemode/approvals.blood:324` `approval_val_at` → `host_blood.db.sql_val_at`
7. `toolkits/codemode/assessment_recovery.blood:189` `ar_uuid` & `toolkits/subagents/witness_recovery.blood:262` `wr_uuid` → `host_blood.util.valid_uuid_v4_exact`
8. `toolkits/codemode/codedb.blood:530` `cd_under` & `toolkits/workspace/paths.blood:53` `under` → `host_blood.util.path_under` *(double-check edge cases with trailing `/` or root paths before replacing `workspace.under`!)*
9. `toolkits/subagents/dispatch.blood:27` `child_text_valid` & `workers/coordination.blood:407` `coord_field_valid` → `host_blood.util.non_empty_field`
10. `toolkits/workspace/bash.blood:721` `lab_bytes_eq` → `host_blood.util.bytes_eq`
11. `toolkits/workspace/pinned_scan.blood:475` `ps_without_newline` & `workers/checkpoint.blood:241` `ck_trim_line` → `host_blood.util.strip_trailing_newline`

## Verification

- `cd apps/host-blood && nix develop ../.. -c blood check --all-errors` → `ok: check`
- `git diff --check` → clean
- Optional: one single-file `blood test` probe (e.g. `src/workers/__test__/capabilities_tests.blood`) after `ok: check`.
