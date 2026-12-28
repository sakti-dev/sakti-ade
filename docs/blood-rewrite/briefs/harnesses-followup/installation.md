# Brief — Harness Follow-up #2: Provider Installer (`installation.blood`)

Implementation only. Do NOT edit tests, run `cargo`/`forge`/`blood` commands, or modify any file outside `apps/host-blood/src/harnesses/installation.blood`.

## Artifacts

| Artifact | What to use |
| --- | --- |
| Starter module | `apps/host-blood/src/harnesses/installation.blood` — fill in all `TODO(#2)` functions while keeping existing signatures and public types. |
| Rust reference | `apps/host/src/harnesses/installation/mod.rs` (lines 1-758) |
| Existing Blood helpers | `apps/host-blood/src/harnesses/roles.blood` (`HarnessError`), `disk.blood` (`harness_ensure_dir_private`, `harness_write_private`, `harness_read_bounded`), `archive.blood` (`HARNESS_ARCHIVE_LIMIT`, `harness_archive_sha`, `harness_archive_entry_allowed`), `apps/host-blood/src/harnesses/providers/codex/release.blood` (`CODEX_VERSION`, `CODEX_ENTRY`, `codex_release_asset`) |

## Requirements

Implement the full baseline installer logic in `host_blood.harnesses`:
1. `harness_install_relative(agent_id, command, is_npx)`:
   - `"codex"` → `CODEX_ENTRY` (`"runtime/bin/codex"`)
   - `"mistral-vibe"` → `".venv/bin/vibe-acp"`
   - `is_npx == true` → `"node_modules/.bin/${command}"`
   - else → `command`
2. `harness_install_blank_status(agent_id, requested_version, os, arch, has_binary, has_npx)`:
   - Mirror `blank(r)` in `installation/mod.rs`: `UnsupportedPlatform` if `os != "linux"`, or `agent_id == "codex"` and `codex_release_asset(os, arch).is_none()`, or `!has_binary && !has_npx`; else `NotInstalled`.
3. `harness_install_url_allowed(url, expected_host)`:
   - Require `https://`, reject credentials (`@` before path), fragment (`#`), control chars, and require exact lowercase host match before `/`, `?`, or end-of-string.
4. `harness_install_sha512_sri(bytes)`:
   - Return `"sha512-<base64>"` using `std.crypto.sha512` (or if unavailable in stdlib, check via exact helper — actually check if `std.crypto.sha512` exists; if not, note clearly and implement RFC 4648 base64 over SHA-512 in pure Blood!).
5. `harness_install_not_platform(values_json, host)`:
   - Port `not_platform(values, host)` from `installation/mod.rs:716-731`.
6. `harness_install_valid_v4_uuid(value)`:
   - Parse with `std.Uuid.parse`, verify lowercase canonical `std.Uuid.text(u) == value`, version nibble `4` (char index 14 == `'4'`), RFC4122 variant nibble (`'8'|'9'|'a'|'b'` at index 19).
7. `harness_install_read_ledger(root)` / `harness_install_save_ledger(root, ledger)` / `harness_install_recover(root, records)`:
   - Path: `<root>/harnesses/operations.json`, bounded to `32 * 1024 * 1024` bytes.
   - Missing file → empty default ledger.
   - Recover converts `Installing` entries: if `active.json` under `<root>/harnesses/<key>/active.json` parses cleanly, `op == request_id`, `relative` matches, `op` is v4 UUID, `version` & `integrity` non-empty, and binary path resolves inside `<base>/versions/<op>/` with matching SHA-256 → `Installed`; else `Failed` with `Interrupted`.
8. `harness_install_validate_active(base, record, active)`:
   - Mirror `Active::checked` from `installation/mod.rs:36-78` (for `codex`, require `active.version == record.version` and `active.relative == CODEX_ENTRY`; for non-codex, check regular executable inside canonical `<base>/versions/<op>` and `file_sha == active.sha256` — note: check `std.sys.Fs` symlink/canonical APIs cleanly).
9. `harness_install_status(root, record)`:
   - Mirror `Harnesses::status` (lines 150-173): lookup latest receipt in ledger, fall back to blank status, re-verify `active.json` if `active_version.is_some()`.
10. `harness_install_activate(root, record, request_id, active)`:
    - Atomically persist `<base>/active.json` and update ledger status to `Installed` (or fail closed with `StoreUnavailable` / `InvalidManifest`).
11. `harness_install_check_request(record, req, ledger)`:
    - Port request validation & idempotent replay logic from `Harnesses::install` (lines 180-220): v4 UUID check, replay if same `agent_id` + `requested_version`, conflict if different, `registry_version_conflict`, refuse `"pi"` (native Pi setup must never download retired ACP bridge), `unsupported_platform`, `installation_in_progress`.

## Blood syntax reminders
- Use `if expr is .Some(x)` (never `if let`), no `as` casts, `.clone()` on borrowed `str` (never `.to_owned()` on `str`).
- Close linear fds with `defer std.sys.Fs.close_quiet(move fd)` before `?`.
- Keep `//` file headers (no blank line after `///`).
