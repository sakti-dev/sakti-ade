# Brief — Harness Follow-up #4: Systemd Transient Scopes & Cleanup (`process_scope.blood`)

Implementation only. Do NOT edit tests, run `cargo`/`forge`/`blood` commands, or modify any file outside `apps/host-blood/src/harnesses/process_scope.blood`.

## Artifacts

| Artifact | What to use |
| --- | --- |
| Starter module | `apps/host-blood/src/harnesses/process_scope.blood` — fill in all `TODO(#4)` functions while keeping existing signatures and public types. |
| Rust references | `apps/host/src/harnesses/process/systemd.rs` (lines 1-300+), `scopes.rs` (lines 1-300+), `gate.rs` (lines 1-108), `cleanup.rs` (lines 1-96), `adopted.rs` (lines 1-117) |
| Existing Blood helpers | `apps/host-blood/src/harnesses/roles.blood` (`HarnessError`) |

## Requirements

Implement pure validation, receipt modeling, D-Bus parsing, and trusted-tool lookup in `host_blood.harnesses`:
1. `harness_systemd_tool(name)`:
   - Look in `/run/current-system/sw/bin/<name>` then `/usr/bin/<name>`.
   - Accept only regular file owned by uid 0 with `mode & 0o022 == 0`.
2. `harness_systemd_cgroup_path(path)`:
   - Require leading `/`, not `"/"`, no `".."`, no `"//"`, and canonical path equal to `"/sys/fs/cgroup${path}"`. (Also provide a pure `harness_systemd_cgroup_syntax_ok(path)` helper for unit testing without live sysfs.)
3. `harness_systemd_unit_object_path(unit)`:
   - Port `systemd.rs:116-127`: lowercase ASCII / digit / `-` / `.`, non-empty, escape `-` → `_2d` and `.` → `_2e`, prefix `/org/freedesktop/systemd1/unit/`.
4. `harness_systemd_bus_string(line)`, `harness_systemd_bus_bool(line)`, `harness_systemd_bus_invocation(line)`:
   - Exact ports of `systemd.rs:129-170`:
     - `bus_string`: `s "<val>"`, non-empty, no `\`, `"`, or control chars.
     - `bus_bool`: `"b true"` / `"b false"`.
     - `bus_invocation`: `ay 16 <16 decimal u8 bytes>`, lowercase 32-hex, not all zeros.
5. `ScopeReceipt` helpers (`harness_scope_unit_name`, `harness_scope_slice_name`, `harness_scope_receipt_file`, `harness_scope_valid_binding`, `harness_scope_matches_live`, `harness_scope_is_scratch_name`):
   - Exact ports of `scopes.rs:68-107` and `183-187`:
     - `unit = "sakti-${owner}-${launch}.scope"`
     - `slice = "sakti${owner_without_hyphens}.slice"`
     - `file = "worker-${op}.json"` if `operation` is `Some(op)` else `"launch-${launch}.json"`
     - `valid_binding`: both `None`, OR 32-hex non-zero invocation + valid absolute group ending with `"/${slice}/${unit}"` without `".."` or `"//"`.
     - `scratch`: `.${uuid_v4}.tmp`.
6. `harness_systemd_populated(events_text)`:
   - Parse `cgroup.events` text for `"populated 0"` → `false`, `"populated 1"` → `true`, else error.
7. `harness_scope_proc_cgroup_matches(proc_cgroup_text, group)`:
   - For live membership: `proc_cgroup_text.trim() == "0::${group}"`.
   - For adopted drain: matches `"0::${group}\n"` or `"0::${group} (deleted)\n"`.
8. `harness_scope_run_argv(unit, slice, pid)`:
   - Build exact `busctl --user --no-pager --timeout=1 get-property ...` argument lists for `Unit` and `Scope` inspection (mirroring `systemd.rs:173-239`).
9. `harness_scope_parse_unit_props(text)` and `harness_scope_parse_scope_props(text)`:
   - Parse the 5-line `Unit` reply and 3-line `Scope` reply from `busctl` cleanly into structs.

## Blood syntax reminders
- Use `if expr is .Some(x)` (never `if let`), no `as` casts, `.clone()` on borrowed `str`.
- Keep `//` file headers (no blank line after `///`).
