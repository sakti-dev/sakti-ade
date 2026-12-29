# Wave 1C — Adopt `host_blood.util` Helpers in `src/plan/**`, `src/projects/**`, `src/skills/**`

Read [README.md](README.md) first and follow every rule strictly.

## Owned Paths

- `apps/host-blood/src/plan/**`
- `apps/host-blood/src/projects/**`
- `apps/host-blood/src/skills/**`
- Do NOT touch any file outside those three directories.
- Do NOT delete `pub fn now_ms()` in `src/plan/turns.blood` or `src/projects/onboarding/session.blood` (keep them untouched for this wave; integration owner handles removal after all lanes merge).

## Targets

1. **Hardened Git guards (`git_guard_base` / `git_guard_offline` / `git_guard_probe`):**
   - `src/plan/exploration_evidence.blood` (`ev_git_guard`, line ~320) → `git_guard_probe` + keep `core.quotePath=false`, `--literal-pathspecs`
   - `src/plan/exploration_pins.blood` (`pins_git_guard`, line ~100) → `git_guard_offline`
   - `src/projects/checkout.blood` (`git_guard`, line ~61) → `git_guard_offline`
   - `src/projects/clone.blood` (line ~179) → check flags, call matching `git_guard_*` + keep extras verbatim
   - `src/projects/onboarding/review.blood` (`guards`, line ~673) → `git_guard_probe` + keep `--literal-pathspecs` and any other extra flags verbatim
   - `src/projects/workspace_views.blood` (`view_git_guards`, line ~207) → **IMPORTANT:** this file uses `core.quotePath=true`! Call `git_guard_offline` (or `git_guard_probe` only if `commit.gpgsign=false` is already present — check first!) and **preserve `core.quotePath=true`**, `core.untrackedCache=false`, `core.splitIndex=false`, `core.attributesFile=/dev/null`, `core.excludesFile=/dev/null` verbatim!
   - `src/skills/fs_services.blood` (line ~128) → check flags, call matching `git_guard_*` + keep extras verbatim
2. **SHA-256 / hex (`sha256_hex`):**
   - `src/skills/verify_reader.blood`: `vr_sha256_hex` (~432)
   - Check `rg -n "hex_lower|sha256" apps/host-blood/src/{plan,projects,skills}/` for any others.
3. **UUID validators (`valid_uuid` / `valid_uuid_v4_exact` — check case/version strictly!):**
   - `src/plan/mission_observation.blood`: `canonical_uuid` (~17) — keep `pub` signature delegating to `host_blood.util.valid_uuid_v4_exact` if identical (verify variant check!)
   - `src/plan/turns.blood`: `request_uuid` (~213) — check trim/lowercase semantics; reuse `valid_uuid_v4_exact` or `valid_uuid` inside while preserving `pub` return type `Option<str>`
   - `src/projects/onboarding/session.blood`: `uuid4` (~659)
   - `src/skills/fs_services.blood`: `valid_uuid_text` (~16), `canonical_uuid_text` (~31)
   - `src/skills/registry.blood`: `registry_uuid` (~80)
   - `src/skills/workflow.blood`: `workflow_uuid` (~107)
   - Leave `deterministic_uuid` / `local_skill_uuid` (`src/skills/install.blood`) untouched (they generate UUIDs, not validate them).
4. **OID checks:**
   - Check `rg -n "valid_oid|full_oid|len\(\) != 40" apps/host-blood/src/{plan,projects,skills}/` and replace any lowercase 40/64 checks with `host_blood.util.is_full_oid`.
5. **Internal `now_ms()` calls inside `plan/` / `projects/` / `skills/`:**
   - Leave the `pub fn now_ms()` definitions in `plan/turns.blood` and `projects/onboarding/session.blood` intact; switch any `host_blood.plan.now_ms()` / `host_blood.projects.onboarding.now_ms()` calls outside their own files to `host_blood.util.now_ms()`.

## Verification

- `cd apps/host-blood && nix develop ../.. -c blood check --all-errors` → `ok: check`
- Optional single-file probe: `blood test src/plan/__test__/exploration_pins_tests.blood`
- `git diff --check` clean
