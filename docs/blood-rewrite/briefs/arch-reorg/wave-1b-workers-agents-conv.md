# Wave 1B — Adopt `host_blood.util` Helpers in `src/workers/**`, `src/agents/**`, `src/conversations/**`

Read [README.md](README.md) first and follow every rule strictly.

## Owned Paths

- `apps/host-blood/src/workers/**`
- `apps/host-blood/src/agents/**`
- `apps/host-blood/src/conversations/**`
- Do NOT touch any file outside those three directories.

## Targets

1. **Newline helper (`strip_trailing_newline` → `without_final_newline`):**
   - `src/workers/checkpoint.blood`: replace all `host_blood.util.strip_trailing_newline` calls with `host_blood.util.without_final_newline`.
2. **Hardened Git guards:**
   - `src/workers/checkpoint.blood` (line ~165 / `core.hooksPath=/dev/null` block): call matching `git_guard_*` and keep every extra flag verbatim.
3. **SHA-256 / hex (`std.enc.hex_32` / `sha256_hex` / `sha256_bytes_hex`):**
   - `src/workers/assessment_owner.blood`: `woa_sha256_text` (~859), `woa_hex_lower` (~864)
   - `src/workers/permission_continuation.blood`: `hex_lower` (~35)
   - `src/workers/recovery_notice_store.blood`: `rn_sha256_hex` (~685) → `sha256_bytes_hex`
   - `src/agents/providers/pi/profile_identity.blood`: `pi_profile_hex_lower` (~6)
4. **OID validators (`host_blood.util.is_full_oid` — lowercase 40/64 only!):**
   - `src/workers/chat.blood`: `wc_full_oid` (~763)
   - `src/workers/assessment_owner.blood`: `woa_oid` (~876)
   - `src/workers/recovery_notice_store.blood`: line ~988
   - Keep any helper that accepts **uppercase** hex and note it in your handoff!
5. **UUID validators (`valid_uuid` / `valid_uuid_v4_exact` — check case/version strictly!):**
   - `src/workers/assessment_owner.blood`: `woa_valid_uuid` (~905)
   - `src/workers/recovery_notice_store.blood`: `rn_canonical_uuid` (~1030)
   - `src/workers/attempt_details/keys.blood`: `canonical_uuid` (~17) — check `pub` callers and delegate cleanly to `valid_uuid_v4_exact` if identical!
   - `src/agents/lifecycle/installation.blood`: `harness_install_valid_v4_uuid` (~358) — keep `pub` wrapper delegating if external callers exist
   - `src/agents/lifecycle/process_scope.blood`: `scope_uuid_v4` (~299)
   - `src/agents/preferences.blood`: `preferences_uuid` (~122)
   - `src/agents/profiles.blood`: `profiles_uuid` (~87)
   - `src/conversations/context_capture.blood`: `raw_uuid` (~154)
6. **Upward `now_ms()` calls → `host_blood.util.now_ms()`:**
   - `src/workers/graph_chat_store.blood` (~388, 465, 539, 704) — replaces `host_blood.plan.now_ms()`
   - `src/workers/coordination.blood` (~678) — replaces `host_blood.projects.onboarding.now_ms()`
   - `src/workers/run.blood` (~369) — replaces `host_blood.projects.onboarding.now_ms()`
   - `src/conversations/context_capture.blood` (~34, 116, 140, 231, 235) — replaces `host_blood.projects.onboarding.now_ms()`
   - Run `rg -n "(plan|onboarding)\.now_ms" apps/host-blood/src/{workers,agents,conversations}/` to catch all occurrences.

## Verification

- `cd apps/host-blood && nix develop ../.. -c blood check --all-errors` → `ok: check`
- Optional single-file probe: `blood test src/workers/__test__/checkpoint_tests.blood`
- `git diff --check` clean
