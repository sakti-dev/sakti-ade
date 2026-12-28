# Brief — Harness Follow-up #3: Credential Store & Auth Probes (`credential_store.blood`)

Implementation only. Do NOT edit tests, run `cargo`/`forge`/`blood` commands, or modify any file outside `apps/host-blood/src/harnesses/credential_store.blood`.

## Artifacts

| Artifact | What to use |
| --- | --- |
| Starter module | `apps/host-blood/src/harnesses/credential_store.blood` — fill in all `TODO(#3)` functions while keeping existing signatures and public types. |
| Rust references | `apps/host/src/harnesses/credentials/store.rs` (lines 1-202), `apps/host/src/harnesses/credentials/probe.rs` (lines 1-119), `apps/host/src/harnesses/credentials/http.rs` (lines 1-287) |
| Existing Blood helpers | `apps/host-blood/src/harnesses/credentials.blood` (`CredentialAuthStatus`, `CredentialStatus`, `harness_credential_status`, `harness_parse_private_key`), `apps/host-blood/src/harnesses/roles.blood` (`HarnessError`) |

## Requirements

Implement in `host_blood.harnesses`:
1. Credential slots (`harness_credential_slots`, `harness_credential_slot_index`):
   - Mirror `SLOTS` from `apps/host/src/harnesses/credentials/mod.rs` (inspect that file first to confirm exact agent/provider/field table!).
2. Safe descriptor-relative traversal & owner-private file store:
   - `harness_credential_read(root, slot) -> Option<str>`:
     - Traverse `<root>/harnesses/<agent>/worker-auth/<provider>.json` (for `agent == "pi"`) or `<root>/harnesses/<agent>/worker-auth.json` (others), using `O_DIRECTORY | O_NOFOLLOW` via `std.os.open` / `std.sys.Fs` checking `uid == euid` and `mode & 0o022 == 0` on every directory component.
     - Open target with `O_NOFOLLOW | O_NONBLOCK | O_NOCTTY`, verify regular file, `uid == euid`, mode `(0o400 | 0o600)`, `nlink == 1`, size `<= 16384`, parse via `harness_parse_private_key`.
   - `harness_credential_replace(root, slot, key: Option<str>) -> bool`:
     - Returns `false` if missing directory on DELETE or unchanged content (preserving inode and generation).
     - On `Some(key)`, writes `.worker-<uuid>.tmp` with `O_CREAT | O_EXCL | O_WRONLY | O_NOFOLLOW | O_CLOEXEC` mode `0o600`, validates `uid == euid`, `mode & 0o7777 == 0o600`, `nlink == 1`, writes `{"<field>":"<key>"}`, fsyncs, renames into place, fsyncs parent dir.
     - On `None`, validates existing file first, then removes and fsyncs parent dir.
   - `harness_credential_probe_spec(provider, key) -> Option<CredentialProbeSpec>`:
     - Port exact fixed endpoints and headers from `credentials/probe.rs:13-46`:
       - `openai` → `https://api.openai.com/v1/models`, `authorization`, `Bearer <key>`
       - `mistral` → `https://api.mistral.ai/v1/models`, `authorization`, `Bearer <key>`
       - `openrouter` → `https://openrouter.ai/api/v1/key`, `authorization`, `Bearer <key>`
       - `anthropic` → `https://api.anthropic.com/v1/models`, `x-api-key`, `<key>`, extra `anthropic-version: 2023-06-01`
       - `google` → `https://generativelanguage.googleapis.com/v1beta/models`, `x-goog-api-key`, `<key>`
       - Reject any CR/LF/control bytes in `key` and any unknown provider.
     - Never include `key` in any error or debug text.
   - `harness_credential_probe_status(http_status: Option<u16>) -> CredentialAuthStatus`:
     - `200..=299` → `.Verified`, `401` → `.Rejected`, else → `.Unavailable`.
   - `CredentialEvidence` (`harness_credential_observe`):
     - Track volatile SHA-256 fingerprint, monotonic `generation` (checked add, fail on overflow), and `auth_status`; reset to `.NotChecked` when `changed` or fingerprint differs.
   - HTTP route parsing helpers (`harness_credential_resolve_route`, `harness_credential_json_content_type`):
     - Port `resolve` and `json_type` from `credentials/http.rs`.

## Blood syntax reminders
- Use `if expr is .Some(x)` (never `if let`), no `as` casts, `.clone()` on borrowed `str`.
- Close linear fds before `?` on every error path.
- Keep `//` file headers (no blank line after `///`).
