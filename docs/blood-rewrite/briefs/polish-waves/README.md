# Polish Waves — Shared Worker Guidance

Waves to clear the remaining `bandage` findings (`duplicate-function` 19 → ~0, `unused-field` 5 → 3) and refactor the worst cognitive-complexity hotspots (`> 50` in `agents/`) without changing external behavior or breaking parity.

Read [AGENTS.md](../../../../AGENTS.md), [blood SKILL](../../../../.agents/skills/blood/SKILL.md), and [blood-troubleshoot SKILL](../../../../.agents/skills/blood-troubleshoot/SKILL.md) before editing.

## Execution Rules

1. **Strict path ownership:** Edit **only** the files listed in your brief. Report cross-lane findings in your handoff instead of touching sibling lanes.
2. **One Blood build/test process at a time** per worktree. Run checks from `apps/host-blood/` inside `nix develop ../.. -c ...`.
3. **Never run bare `cargo check`/`build`/`test`/`nextest`.** (These waves are Blood-only.)
4. **Never commit or push.** Leave edits unstaged/clean in your assigned worktree for the integration owner.
5. **No behavior changes:** Preserve public signatures, `needs` clauses, error codes, JSON shapes, and wire contracts verbatim.
6. **Verify before handoff:**
   - Run `cd apps/host-blood && nix develop ../.. -c blood check --all-errors` until `ok: check`.
   - Run **at most** one sequential single-file `blood test <file>` probe if you changed a helper with a dedicated test file (only **after** `ok: check`). Do **not** pass multiple directories or run `for` loops over `blood test`.
   - Optionally check `/home/eekrain/.local/bin/bandage --fail-on never <your-dir>` if installed (not on default `PATH`).

## Verified Shared Leaf Helpers (use these — do NOT duplicate)

- `host_blood.util` (`src/util/text.blood`, `src/util/git.blood`, `src/util/time.blood`, `src/util/json.blood`):
  - `valid_uuid(str)`, `valid_uuid_v4_exact(str)`
  - `contains_str(Vec<str>, str)`
  - `path_within(root, path)`, `path_under(root, path)`
  - `strip_trailing_newline(str) -> Option<str>`
  - `bytes_eq([u8], [u8]) -> bool`
  - `non_empty_field(str, u64) -> bool`
  - `is_model_component_byte(u8) -> bool`
  - `is_clean_label(str, u64) -> bool`
  - `is_ascii_digits(str)`, `hex_nibble(u8)`
  - `fs_present(path) -> Option<bool>`, `unlink_quiet(dir, name)`
  - `now_ms() -> u64`, `remaining_ns(u64) -> u64`
  - `git_program()`, `git_environment()`, `without_final_newline(str)`, `is_regular_file(str)`, `is_full_oid(str)`, `discard_tree(...)`, `utf8_text(...)`, `sha256_hex(str)`
  - `json_kind`, `json_field`, `json_opt_{str,u64,bool}`, `json_next_field`, `json_next_elem`, `json_unique`, `has_control_char`
- `host_blood.db` (`src/db/conn.blood`):
  - `db_open_options`, `sql_error_retryable`, `sql_error_label`, `sql_opt_text`
  - `sql_val_at(rows, row, col)`, `sql_int_at`, `sql_opt_text_at`
  - `sql_rows_auto(s, params)`, `sql_rows_tx(tx, s, params)`, `sql_exec_tx(tx, s, params)`
  - `sql_table_exists(name)`, `sql_table_exists_tx(tx, name)`, `sql_exec_script_tx(tx, script)`
- `host_blood.agents` (`src/agents/provider_registry.blood`):
  - `ProviderKind`, `ProviderSpec`, `provider_spec(kind)`, `all_provider_specs()`, `provider_spec_by_id(id)`, `is_managed_agent_id(id)`
  - `provider_thinking_option(spec)`, `provider_option_key_valid(spec, key)`, `provider_thinking_value_valid(spec, val)`
  - `valid_provider_token`, `valid_strict_provider_token`, `split_provider_slash_model`, `valid_provider_model`, `validate_provider_selection`
  - `managed_default()`, `prompt_blocks(request)`
- `host_blood.workers` (`src/workers/capabilities.blood`):
  - `capability_mode_from_label(str) -> Option<CapabilityMode>`

## Blood `0.0.25` Traps & Learned Knowledge (check before editing!)

1. **NEVER name a production file `*_spec.blood`:** `blood build` excludes `*_spec.blood` as a spec/test filename and fails with `[load] rejected unbound_name` on every caller, even though `blood check`, `blood load`, `blood show`, and `blood test` all succeed! Always use `*_registry.blood` or `*_contract.blood` for production files.
2. **`priv` visibility is namespace-private, NOT file-private:** Before deleting a `priv fn`, `rg -n "\b<name>\b"` across the entire namespace directory (and `__test__/`).
3. **`view_escapes` in `for` loops & `get_view`:** Never return a borrowed `for` element (`spec`) or pass `view str` from `get_view()` into `sql"..."` (poisons `sql.QueryBuilder.val` globally and disables caching). Use `.clone()` or `get_cloned()`.
4. **`moved_read_param`:** Non-`Copy` fields (`str`, `Vec`, `Map`) cannot be moved out of a borrowed parameter — call `.clone()` or mark the parameter `move`.
5. **No `Copy` on structs/enums with `str`:** `str` is owned affine.
6. **Layers cannot capture `mut` borrows, layer-local `let` bindings require explicit types (`let x: T = ...`), and layer-level `let` initializers reject field projections (`layer_step`)** — move field-access logic into a `priv fn` helper or layer method body. Keep mutable state in `std.sync.Shared<Mutex<T>>` with `defer release_mutex`.
7. **`sql.sqlite.Open` enables `foreign_keys = ON` by default.** Never add nested `provide { sql.sqlite.Open }` inside a helper called from inside a layer that needs `sql.Db`.
8. **Always run `blood check --all-errors` to `ok: check` BEFORE `blood test <file> --list`.** One failing definition disables verdict caching across the whole package.
9. **`python3` is not on bare bash `PATH`:** use `nix develop -c python3 -B`.
10. **`bandage` path:** `/home/eekrain/.local/bin/bandage` (not on Nix shell `PATH`).
11. **Do NOT touch `RuntimeLimits.{memory_limit_bytes, stack_limit_bytes, max_result_bytes}`** (`psychoscript-helper/*.blood.in` reads/initializes them).
12. **Do NOT delete `agents/lifecycle/` or `test-only-definition` / `unbuilt-variant` parity code** in these waves.
13. **Check `git diff --check`** before handoff (no trailing blank lines at EOF).

## Handoff Format

1. Changed files (`git diff --shortstat`).
2. Items consolidated/refactored vs kept (and why).
3. Exact `blood check --all-errors` result + timing.
4. Any single-file `blood test` probe output (if run).
5. Cross-lane blockers / follow-ups (none if clean).
