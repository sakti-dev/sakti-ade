# Wave 1A — Adopt `host_blood.util` Helpers in `src/missions/**`

Read [README.md](README.md) first and follow every rule strictly.

## Owned Paths

- `apps/host-blood/src/missions/**` (production files only; do NOT edit `__test__/` unless a deleted private helper breaks compilation, and report it)
- Do NOT touch any file outside `apps/host-blood/src/missions/`.

## Targets

1. **Hardened Git guards (`git_guard_base` / `git_guard_offline` / `git_guard_probe`):**
   - `src/missions/approval/approval.blood` (`pf_git_guard`, line ~1430) → `git_guard_base`
   - `src/missions/build/freeze.blood` (line ~131) → check flags, call matching `git_guard_*` + keep extras
   - `src/missions/build/preparation.blood` (line ~1142) → check flags, call matching `git_guard_*` + keep extras
   - `src/missions/build/preview.blood` (line ~622) → check flags, call matching `git_guard_*` + keep extras
   - `src/missions/integration/git.blood` (`guards`, line ~324) → `git_guard_probe` + keep `--literal-pathspecs` (and any other extra flags verbatim)
   - `src/missions/lifecycle/handoff.blood` (line ~168) → check flags, call matching `git_guard_*` + keep extras
   - `src/missions/merge/git.blood` (`mg_guards`, line ~651) → `git_guard_probe` + keep extras verbatim
   - `src/missions/merge_assessment_owner.blood` (line ~1728) → check flags, call matching `git_guard_*` + keep extras
   - `src/missions/specify/references.blood` (`ref_git_guard`, line ~907) → `git_guard_probe` + keep `core.quotePath=false`, `--literal-pathspecs`
   - `src/missions/verify/multi_verify.blood` (`mv_guards`, line ~812) → `git_guard_probe` + keep extras verbatim
   - `src/missions/verify/pinned_evidence.blood` (`pe_guards`, line ~220) → `git_guard_offline` + keep extras verbatim
   - `src/missions/workspace_views.blood` (`ws_git_guard`, line ~803) → `git_guard_offline` + keep extras verbatim
2. **SHA-256 / hex (`std.enc.hex_32` / `sha256_hex`):**
   - `src/missions/merge_assessment_owner.blood`: `ma_hex_lower` (~1530), `ma_sha256_text` (~1542)
   - `src/missions/build/preview.blood`: `sha256_of_text` (~1714) — preserve `Option<str>` wrapper only if needed, otherwise call `sha256_hex`
   - `src/missions/specify/leader_tools.blood`: `lt_hex_lower` (~254)
   - `src/missions/specify/references.blood`: `ref_hex_lower` (~485), `reference_digest` (~497)
   - Any other `*_hex_lower` / `*_sha256*` you encounter inside `src/missions/`.
3. **OID validators (`host_blood.util.is_full_oid` — lowercase 40/64 only!):**
   - `src/missions/approval/approval.blood`: `pf_valid_oid` (~1462)
   - `src/missions/build/freeze.blood`: `fz_full_oid` (~92)
   - `src/missions/build/preview.blood`: `pv_valid_oid` (~584)
   - `src/missions/build/sqlite.blood`: `valid_oid` (~723)
   - `src/missions/lifecycle/handoff.blood`: `hh_full_oid` (~141)
   - `src/missions/merge_assessment_owner.blood`: `ma_oid` (~1547)
   - `src/missions/specify/leader_tools.blood`: line ~705
   - `src/missions/specify/references.blood`: `ref_full_oid` (~970)
   - `src/missions/work_slices/multi_scheduler.blood`: `valid_oid` (~2055)
   - `src/missions/workspace_views.blood`: `ws_valid_oid` (~842)
   - Keep any helper that accepts **uppercase** hex and note it in your handoff!
4. **UUID validators (`valid_uuid` / `valid_uuid_v4_exact` — check case/version strictly!):**
   - `src/missions/approval/approval.blood`: `canonical_uuid` (~416)
   - `src/missions/approval/explore_reports.blood`: `er_canonical_uuid` (~31)
   - `src/missions/approval/leader_retry.blood`: `lr_canonical_uuid` (~42)
   - `src/missions/approval/permission_preference.blood`: `pp_canonical_uuid` (~30)
   - `src/missions/merge/assessment_journal.blood`: `maj_uuid` (~964)
   - `src/missions/merge_assessment_owner.blood`: `ma_valid_uuid` (~1577)
   - `src/missions/specify/leader_control.blood`: `lc_valid_uuid` (~206)
   - `src/missions/specify/validation.blood`: `valid_uuid` (~367) — already delegates or check if it can stay as a thin `pub` delegate for external callers.
5. **Upward `now_ms()` calls → `host_blood.util.now_ms()`:**
   - `src/missions/specify/coordinator.blood` (~20, 31, 38)
   - `src/missions/specify/leader_tools.blood` (~1924)
   - `src/missions/specify/run.blood` (~833, 974, 978, 981, 991)
   - `src/missions/specify/sqlite.blood` (~368)
   - `rg -n "onboarding\.now_ms|plan\.now_ms" apps/host-blood/src/missions/` to catch all occurrences.

## Verification

- `cd apps/host-blood && nix develop ../.. -c blood check --all-errors` → `ok: check`
- Optional single-file probe: `blood test src/missions/specify/__test__/mount_tests.blood`
- `git diff --check` clean
