# Architecture Reorg Waves — Shared Worker Guidance

Waves executing [architecture-reorg-plan.md](../../architecture-reorg-plan.md).
Read [AGENTS.md](../../../../AGENTS.md), [blood SKILL](../../../../.agents/skills/blood/SKILL.md), and [blood-troubleshoot SKILL](../../../../.agents/skills/blood-troubleshoot/SKILL.md) before editing.

## Execution Rules

1. **Strict path ownership:** Edit **only** the files listed in your brief. Report cross-lane findings in your handoff instead of touching sibling lanes.
2. **One Blood build/test process at a time** per worktree. Run checks from `apps/host-blood/` inside `nix develop ../.. -c ...`.
3. **Never run bare `cargo check`/`build`/`test`/`nextest`.** (Wave 1 is Blood-only.)
4. **Never commit or push.** Leave edits unstaged in your worktree for the integration owner.
5. **Preserve behavior verbatim:**
   - Do **not** alter public signatures, `needs` clauses, error codes, JSON shapes, SQLite table names, or wire contracts.
   - **Git guards:** Keep EVERY caller-specific flag that is not in the helper you call (`core.quotePath=true/false`, `core.attributesFile=/dev/null`, `core.excludesFile=/dev/null`, `core.untrackedCache=false`, `core.splitIndex=false`, `--literal-pathspecs`, `commit.gpgSign` casing if different, etc.). Do **not** silently add or drop any flag!
   - **UUID checks:** Match the exact semantics of the function being replaced:
     - `host_blood.util.valid_uuid(value)` accepts **upper or lower** RFC 4122 v4 UUIDs.
     - `host_blood.util.valid_uuid_v4_exact(value)` requires **lowercase** RFC 4122 v4 UUIDs (`std.Uuid.parse` + `version == 4` + `text == value`).
     - If a local helper accepts non-v4 UUIDs, trims whitespace, lowercases, or returns `Option<str>`, keep that thin difference and delegate the core check (or leave it if semantics genuinely differ, and note why in your handoff).
   - **OID checks:** `host_blood.util.is_full_oid(text)` requires **lowercase** 40- or 64-char hex. If a local helper accepts uppercase hex, do **not** swap it blindly — keep it and note it in your handoff.
   - **SHA-256 / hex:**
     - `host_blood.util.sha256_hex(text: str) -> str` for UTF-8 strings.
     - `host_blood.util.sha256_bytes_hex(bytes: [u8]) -> str` for raw byte slices.
     - `std.enc.hex_32(bytes)` for `[u8; 32]` (replaces `*_hex_lower(bytes: [u8; 32])`).
     - `host_blood.util.hex_bytes(bytes: [u8]) -> str` for variable-length `[u8]` slices.
   - **Newline stripping:** Replace `host_blood.util.strip_trailing_newline` with `host_blood.util.without_final_newline` (identical behavior; do **not** delete `strip_trailing_newline` yourself — the integration owner removes it after all lanes merge).
   - **Clocks:** Replace `host_blood.plan.now_ms()` and `host_blood.projects.onboarding.now_ms()` call sites with `host_blood.util.now_ms()`. Do **not** delete the `pub fn now_ms()` definitions in `plan/turns.blood` or `projects/onboarding/session.blood` (keep them in case external callers/tests still reference them; integration owner decides).
6. **Verify before handoff:**
   - Run `cd apps/host-blood && nix develop ../.. -c blood check --all-errors` until `ok: check`.
   - Run **at most** one sequential single-file `blood test <file>` probe if relevant (only **after** `ok: check`).
   - Run `git diff --check` (no trailing blank lines at EOF or trailing whitespace).

## Verified `host_blood.util` Surface (Wave 1)

- `src/util/git.blood`:
  - `git_guard_base(mut cmd)` (`--no-pager`, `--no-lazy-fetch`, `--no-replace-objects`, `-c core.hooksPath=/dev/null`, `-c core.fsmonitor=false`)
  - `git_guard_offline(mut cmd)` (`git_guard_base` + `-c protocol.allow=never`, `-c maintenance.auto=false`)
  - `git_guard_probe(mut cmd)` (`git_guard_offline` + `-c gc.auto=0`, `-c submodule.recurse=false`, `-c commit.gpgsign=false`)
  - `sha256_hex(text: str) -> str`
  - `sha256_bytes_hex(bytes: [u8]) -> str`
  - `hex_bytes(bytes: [u8]) -> str`
  - `is_full_oid(text: str) -> bool`
  - `without_final_newline(value: str) -> Option<str>`
  - `git_program()`, `git_environment()`, `is_regular_file(str)`, `discard_tree(str)`, `utf8_text(move Vec<u8>)`, `fs_present(str)`, `unlink_quiet(dir, name)`
- `src/util/text.blood`:
  - `valid_uuid(value: str) -> bool` (case-insensitive v4)
  - `valid_uuid_v4_exact(value: str) -> bool` (lowercase exact v4)
  - `is_ascii_digits`, `hex_nibble`, `contains_str`, `path_within`, `path_under`, `bytes_eq`, `non_empty_field`, `is_model_component_byte`, `is_clean_label`
- `src/util/time.blood`:
  - `now_ms() -> u64`, `remaining_ns(u64) -> u64`

## Blood `0.0.25` Traps (check before editing!)

1. **NEVER name a production file `*_spec.blood`** (excluded from cdylib builds).
2. **`priv` visibility is namespace-private, NOT file-private:** `rg -n "\b<name>\b"` across the entire namespace directory (and `__test__/`) before deleting a `priv fn`.
3. **`view_escapes` & `moved_read_param`:** Use `.clone()` / `get_cloned()` instead of returning borrowed `for` elements or passing `view str` into `sql"..."`.
4. **No `Copy` on structs/enums with `str`.**
5. **Layers cannot capture `mut` borrows; layer-local `let` needs explicit types; layer-level `let` initializers reject field projections.**
6. **Always run `blood check --all-errors` to `ok: check` BEFORE `blood test <file> --list`.**
7. **`python3` requires `nix develop -c python3 -B`.** `bandage` is at `/home/eekrain/.local/bin/bandage`.

## Handoff Format

1. Changed files (`git diff --shortstat`).
2. Items replaced vs intentionally kept (with exact semantic reason for every kept item).
3. Exact `blood check --all-errors` result + timing.
4. Single-file `blood test` probe output (if run).
5. `git diff --check` result.
6. Cross-lane blockers / follow-ups (none if clean).
