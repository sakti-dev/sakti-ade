# Wave 1B — Missions duplicate-function cleanup

Read [README.md](README.md) first.

## Owned Paths (edit ONLY these)

- `apps/host-blood/src/missions/integration/git.blood`
- `apps/host-blood/src/missions/lifecycle/handoff.blood`
- `apps/host-blood/src/missions/merge/git.blood`
- `apps/host-blood/src/missions/specify/leader_control.blood`
- `apps/host-blood/src/missions/specify/run.blood`
- `apps/host-blood/src/missions/specify/sqlite.blood`
- `apps/host-blood/src/missions/specify/takeover_access.blood`
- `apps/host-blood/src/missions/specify/validation.blood`
- `apps/host-blood/src/missions/work_slices/adjustment.blood`
- `apps/host-blood/src/missions/work_slices/leader_adjustment.blood`
- `apps/host-blood/src/missions/work_slices/multi_scheduler.blood`
- `apps/host-blood/src/missions/verify/chat.blood`
- `apps/host-blood/src/missions/verify/codedb_access.blood` (read-only unless making `verify_code_db_available` `pub` is needed)

## Targets

Before deleting any `priv fn`, confirm callers across its namespace directory with `rg -n "\b<name>\b"`.

1. `missions/integration/git.blood:213` `listed` → `host_blood.util.contains_str`
2. `missions/lifecycle/handoff.blood:136` `hh_text` → `host_blood.db.sql_opt_text_at`
3. `missions/merge/git.blood:537` `mg_present` → `host_blood.util.fs_present`
4. `missions/specify/leader_control.blood:237` `lc_option_key` → `host_blood.agents.provider_option_key_valid(host_blood.agents.provider_spec(.Vibe), key)`
5. `missions/work_slices/leader_adjustment.blood:413` `ladj_option_key` → `host_blood.agents.provider_option_key_valid(host_blood.agents.provider_spec(.Vibe), key)`
6. `missions/specify/run.blood:680` `contains_mount` → `host_blood.util.contains_str`
7. `missions/specify/validation.blood:337` `contains` → delegate to `host_blood.util.contains_str` (if external callers exist) or replace callers
8. `missions/work_slices/adjustment.blood:626` `adjust_contains` → `host_blood.util.contains_str`
9. `missions/work_slices/multi_scheduler.blood:763` `member_contains` → `host_blood.util.contains_str`
10. `missions/specify/run.blood:1204` `leader_code_db_available` → `host_blood.missions.verify.verify_code_db_available()` (confirm `pub` in `verify/codedb_access.blood`)
11. `missions/specify/sqlite.blood:17` `sql_rows_auto` → `host_blood.db.sql_rows_auto`
12. `missions/specify/sqlite.blood:32` `sql_val_at` → `host_blood.db.sql_val_at` *(double-check `get_cloned` vs `to_owned` equivalence!)*
13. `missions/specify/takeover_access.blood:434` `ta_parse_mode` → keep minimal if `PermissionMode` is distinct from `CapabilityMode`, or note in handoff if reusing `host_blood.toolkits.codemode.parse_approval_mode` would worsen a cycle.
14. `missions/verify/chat.blood:190` `vc_table_exists` & `missions/work_slices/leader_adjustment.blood:197` `ladj_table_exists_tx` → wrap `try host_blood.db.sql_table_exists_tx(tx, name) catch { _ => false }` (WAIT: keep `needs { std.sys.Fs, sql.Db }` signature unchanged if callers expect it, or verify `blood check`).
15. `missions/verify/chat.blood:201` `vc_valid_field` → `host_blood.util.is_clean_label`

## Verification

- `cd apps/host-blood && nix develop ../.. -c blood check --all-errors` → `ok: check`
- `git diff --check` → clean
- Optional: one single-file `blood test` probe (e.g. `src/missions/specify/__test__/mount_tests.blood`) after `ok: check`.
