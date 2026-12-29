# Shared Worker Guide — Unified Agent Runtime & Eval SDK

Master plan: [agent-runtime-and-eval-sdk-plan.md](../../../exploration/agent-runtime-and-eval-sdk-plan.md)
Prior SQL migration playbook: [sql-migration/README.md](../sql-migration/README.md)

> **Mandatory worker startup (every lane, every wave):**
> 1. Load `.agents/skills/blood/SKILL.md`. If absent in an isolated worktree, read `/home/eekrain/CODE/sakti-blood-rewrite/.agents/skills/blood/SKILL.md`.
> 2. If `blood check --all-errors` prints `ok: check` and `blood test --list` hangs, slows down, or errors inside a dependency package, load `.agents/skills/blood-troubleshoot/SKILL.md` immediately.
> 3. Do **not** overthink or scan unrelated files or `/nix/store`. Follow the rules below and start editing your assigned files immediately.

---

## 1. Verified Golden References in This Checkout

| Area | Golden example |
| --- | --- |
| SQLite (`sql` + `sql.sqlite`, `@derive(sql.Row)`) | [context_capture.blood](../../../../apps/host-blood/src/conversations/context_capture.blood), [context_capture_tests.blood](../../../../apps/host-blood/src/conversations/__test__/context_capture_tests.blood) |
| Shared DB helpers (`db_open_options`, `sql_opt_text`) | [conn.blood](../../../../apps/host-blood/src/db/conn.blood) |
| Migrations (`NNNN_<name>.sql`) | [migrations.blood](../../../../apps/host-blood/src/db/migrations.blood) |
| Non-blocking Unix socket bridge (`0o600`, `/tmp` fallback) | [lifecycle_socket.c](../../../../apps/host-blood/src/harnesses/providers/pi/lifecycle_socket.c), [codemode_bridge.blood](../../../../apps/host-blood/src/harnesses/providers/pi/codemode_bridge.blood) |
| Provider routing & validation | [managed_adapter.blood](../../../../apps/host-blood/src/harnesses/providers/managed_adapter.blood) |
| Code Mode helper & `tool_search`/`tool_call` | [process.blood](../../../../apps/host-blood/src/toolkits/codemode/process.blood), [provider_contract.blood](../../../../apps/host-blood/src/toolkits/codemode/provider_contract.blood) |
| Redacted raw audit capture (must keep intact) | [context_capture.blood](../../../../apps/host-blood/src/conversations/context_capture.blood) |
| Pinned Blood `0.0.25` stdlib / `pkg/sql` | `/tmp/blood-v0.0.25/std/`, `/tmp/blood-v0.0.25/pkg/sql/` |

---

## 2. Hard Boundaries & Build Limits

1. **Edit ONLY your assigned files.** Do **not** touch `package.blood`, `package.lock`, `migrations/`, `src/db/`, or files assigned to other lanes.
   - If a public signature change in your lane forces a fix outside your assigned list, **stop that edit**, list the exact file:line and needed change in your handoff, and let the integration owner handle it.
2. **Prohibited commands for workers:**
   - No direct `cargo check`, `cargo build`, `cargo test`, or `cargo nextest` (always Forge inside `nix develop`, `--jobs 2` — and workers normally only run `blood check` + optional single-file `--list`).
   - No full runtime test suites, multi-directory `blood test`, `for` loops over test files, or piping slow commands through `| tail` (hides output & exit status).
3. **One Blood build/test process per checkout** (isolated worktrees may run their own `blood check --all-errors`).
4. **Never commit or push** from a worker lane; hand off your diff/file list cleanly.
5. **No `workspace.blood` changes:** `src/evals/**` stays inside `apps/host-blood/` for v1, importing only `pub` items from `host_blood.*` (and zero non-eval files may import `host_blood.evals.*`).

---

## 3. Compiler-First Verification Workflow (Stop-and-Report Rule)

Every lesson from the SQL waves proved that **one** error disables Blood's verdict cache (`0/N` hits) and turns `--list` into multi-minute hangs. Follow this exact loop:

1. **Edit your assigned files** directly from the brief and contracts.
2. **Run `blood check --all-errors` in your worktree:**
   ```sh
   cd apps/host-blood && nix develop ../.. -c blood check --all-errors
   ```
   Fix all diagnostics inside your assigned files until `ok: check` (or until **only** expected cross-lane errors outside your assigned files remain).
3. **Stop-and-report rule:**
   - If the **only** remaining `blood check` error(s) are outside your assigned files, **SKIP `--list` and hand off immediately** with the exact diagnostic output.
   - Never try to "fix" another lane's file just to make `blood check` green.
4. **Single-file `--list` probe (ONLY when `blood check --all-errors` prints `ok: check`):**
   ```sh
   cd apps/host-blood && time timeout 90 nix develop ../.. -c blood test <one-assigned-test-file> --list
   ```
   - Add `-k "<one test name>"` if the file has many tests.
   - Fix any `[access]` / `view_escapes` / `scope=reaching` errors this reveals (never ignore errors in a dependency package).
   - **Never bump `timeout`** if `--list` hangs with zero output — stop, load `blood-troubleshoot`, and report the exact command + timing + `blood check` output.

---

## 4. Lessons Learned From the Rust → Blood Port Waves

Every item below bit previous port waves. Check these before compiling:

1. **Cross-file layers must be `pub layer`:** private `layer` declarations trigger `privacy_violation` when provided from another module or test.
2. **Never write a Blood `layer` for an `extern service`:** services like `ScriptBridge`, `CatalogCacheBridge`, and `PiLifecycleSocket` cannot be implemented by a Blood `layer` (`layer_service_mismatch`). Propagate them in `needs { ... }` up to the real entry point / test boundary (`cli/main.blood`, `iroh_dispatch`).
3. **Default layers only auto-wire at top-level `main()`:** never rely on default-layer auto-wiring inside helpers, tests, or `@export` functions (`iroh_plan_tick`). Changing a shared service's `needs` (like `ProcessRuntime` needing `CodeModeObserver`) breaks **every** caller repo-wide — add an `.Observed` variant instead and provide a `.Noop` layer internally on the existing path.
4. **Worktree skill path:** if `.agents/skills/blood/SKILL.md` is missing in a detached/older worktree, read it from `/home/eekrain/CODE/sakti-blood-rewrite/.agents/skills/blood/SKILL.md`.
5. **Owned copies vs borrowed params (`moved_read_param` / `view_escapes`):** `.clone()` non-`Copy` fields when building owned structs from borrowed parameters, `get_view`, or `wire` buffers; call `std.text.from_utf8_slice(q)` with `match try`, not `.ok()` if it raises.
6. **`std.sys.Clock.Live` only in entry points:** never write `provide { std.sys.Clock.Live }` in a non-`main`/non-`test` function — add `std.sys.Clock` to `needs` (note Blood's misleading diagnostic may ask for the outer service instead of `Clock`).
7. **`dbg(...)` returns a value:** bind `let _ = dbg(...)` in tests/functions when discarding it; remember `dbg(...)` is stripped in release builds (`dbg_in_release` warning).
8. **Use `nix develop -c` for `python3` / tools:** base PATH may lack `python3` or pinned `blood`. Always pass `-B` to `python3` to avoid bytecode caches in the checkout.
9. **Zero-breakage ordering for contract rewrites:** migrate callers onto a new shared engine **before** breaking the old service/enum seam — never break an enum (`ProviderCall`/`AcpReply`) in the same parallel wave that builds its replacement (`runner.blood`).

---

## 5. Lessons Learned From the SQL Migration Waves (`sql` + `sql.sqlite`)

Condensed from [sql-migration/README.md](../sql-migration/README.md) — **all 13 traps still apply** to `src/evals/store.blood` and any SQL test/helper:

1. **Never interpolate a `view` value inside `sql"..."`** (even with `.clone()`). Use `get_cloned(i)` or bind an owned `str` local first. (`blood check` passes, `blood test` poisons `sql:sql.QueryBuilder.val` with `view_escapes` across the whole package!)
2. **Never put `${sql.frag(...)}` inside a plain `"..."` string.** Branch with `if` over complete static SQL strings instead.
3. **Wrap `try { provide { sql.sqlite.Open(...) } { ... } } catch { ... }`:** `Open` itself raises `sql.Error`. Every `sql.*` call inside `try` needs `?`.
4. **Guard missing files before `sql.sqlite.Open`** when read-only / non-creating behavior is expected (`sql.sqlite.Open` creates missing DB files).
5. **Exact arities:** inside `sql.tx` / `sql.tx_write`, `tx.*` takes **1** `sql.Query`; outside tx, `sql.exec(str, [Val])` takes **2** args (or `sql"...".exec()?` takes **0**); DDL scripts use `sql.exec_script(script)?`. Never call top-level `sql.exec` inside `tx_write`.
6. **Row extraction & types:** prefer `@derive(sql.Row)` with `AS <field_name>` aliases; use `val.to_owned()` (NOT `.clone()`) on `rows.items.get_view(r).vals.get_view(c)`; annotate `let x: Option<T> = try { ... }`; use `sql.sqlite.DEFAULT_STMT_CACHE_CAP`, `sql.text(x)`, `sql.int(n)`, `sql.Val.Null`, `host_blood.db.sql_opt_text(opt)`.
7. **Multi-error `catch` & swallowed errors:** do **not** bind typed `err => ...` when `try` raises multiple error types; do **not** add unreachable arms; **explicitly re-raise every domain error variant** and map `sql.Error.{UniqueViolation, ForeignKeyViolation, Constraint}` so broad `_ => fail .Unavailable` never masks bugs.
8. **Lexical `needs { sql.Db }` on layers:** Blood resolves a layer's `needs` at its `provide { Layer }` site, NOT dynamically inside a callee. Open `provide { sql.sqlite.Open(...) }` **outside** `provide { <Layer> }` — never nest two opens on the same DB.
9. **`sql.tx_retry_write` signature:** `sql.tx_retry_write(attempts, |mut tx| -> Result<T, sql.Error> from { try { ... } })` — closure **must** return `Result<T, sql.Error>`.
10. **Zero direct `bsqlite`:** keep `bsqlite` only as the transitive dependency of `sql.sqlite` (already granted in `package.blood`).

---

## 6. New Blood `0.0.25` Traps for Agent Runtime & Eval SDK

1. **`str` is NOT `Copy`:** never write `@derive(Copy, ...)` on structs/enums containing `str` (`ReplyLimitMode`, `CodeModePolicy`, `ToolCallPolicy`, `UsageSample`, etc.). Use `@derive(Eq)` or a `Copy` unit enum.
2. **Layers cannot capture `mut` borrows or widen `fails`:** store mutable observer state in linear `Shared<Mutex<T>>`, and return `ObserverAction` instead of throwing arbitrary errors from observer methods.
3. **`std.tasks.for_n_bounded` parallelism rules:**
   - Signature: `for_n_bounded<T: std.Portable>(n, max_concurrency, f: |u64| -> T from {}) -> Vec<T> needs { Tasks } requires max_concurrency > 0u64`.
   - Runs under `BodyAmbient.Parallel`: closure **cannot** declare `fails`, **cannot** capture non-`shareable` services (`sql.sqlite.Open`, `EvalStore`, `TargetExec`, `Judge`), and **traps** on `max_concurrency == 0`.
   - Always create a fresh `ManagedProviders` inside each task, return `Result<TrialOutcome, EvalError>`, and flush results to the single shared `sql.sqlite.Open` **after** `for_n_bounded` returns.
4. **Compression codec locked to `std.compress.zstd`:** call `std.compress.zstd.{compress, decompress}` with explicit `max_out` (e.g., `16 MiB`). If ever using `deflate`, `deflate_zlib` **must** pair with `inflate_zlib` (never `inflate`).
5. **No capturing closures / `fn` fields inside data enums:** `fn(T) -> R` cannot capture state, declare `needs`/`fails`, or derive `Eq`/`std.Json`. Keep `Gate` and `Scorer` as pure data enums.
6. **Float & JSON safety:** keep `UnitScore` as a plain `struct UnitScore { pub value: f64 }` with `UnitScore.clamp(f64)`. Guard every computed `f64` (including `cost_usd`) with `std.f64.is_finite` (`NaN` serializes to `null`).
7. **Temp dirs & `test` keyword:** `std.r#test.TempDir` is for tests only (`test` is a keyword). In CLI/production code (e.g., `Judge.Agent`), create a `0o700` dir using `std.Uuid.v4()` (`needs { std.sys.Random }`, catch `std.os.Errno`) + `std.sys.Fs.create_dir_mode` + `defer { std.sys.Fs.remove_tree(dir) ?? () }`.
8. **CLI `args` & `main()` wiring:** `std.os.args()[0]` is the **first user argument**, not `argv[0]`. Explicitly `provide` `std.os.Libc`, `std.tasks.PoolTasks`, and `PiLifecycleSocket` in `cli/main.blood`. Handle non-git checkouts cleanly (`git_sha = "unknown"`, `git_dirty = true`).
9. **Live evals vs `blood test`:** run live LLM evals via `blood run host_blood.evals.cli.main -- ...` — **never** `blood test`, which caches verdicts.
10. **Provider-specific traps (Waves 3.5B–D & 4B):**
    - **Vibe:** double JSON-escaping explodes `200 KiB` up to `4–6×` past `MAX_PROMPT_BYTES = 262_144` — cap raw judge prompts at `<= 128 KiB` **and** check post-encode size! Vibe `usage_update` `{used, size}` is a `ContextSnapshot`, **not** input/output tokens.
    - **Pi:** `pi_lifecycle_open` needs `tool_description`/`tool_schema_json` **before spawn**; multiplex short (`15ms`) stdout reads with `pi_lifecycle_poll` in **both** `start` and `next` to avoid deadlocks; accept `stopReason: "toolUse"` + empty answer; preserve `OnboardingRpc`/`PiPreOfferWitness`/`PiSessionBoundary`/`pi_attach_system_prompt`.
    - **Codex:** `item/tool/call` is dynamic tools (always denied!); real `sakti.sakti_codemode` uses `mcp_servers.sakti` + `sakti-mcp-stdio` relay over a Host `0o600` Unix socket + `codemode_config` + `strip_model_catalog`. `thread/tokenUsage/updated` `total` is `Cumulative` (overwrite, never sum!).
    - **Specify DAG naming:** `lc_valid_worker` rejects `"vibe"` (expects `"mistral-vibe"`) — always map through the shared helper from Wave 0.
11. **Replay & `evals.db` invariants:** replay rows never duplicate `trace_blob`; `diff` walks `source_run_id` chains (including replay-of-replay). Enforce `runs.tag UNIQUE`, `FOREIGN KEY(source_run_id)`, `UNIQUE(run_id, target_id, case_id, trial_index)`, and indexes. Judge fenced-JSON parsing must be line-anchored (```` ```json\n ```` / `\n```` ` ````) with `@std.Json(deny_unknown_fields)` and return `Verdict.Unknown` on any failure.
12. **Monotonic vs epoch time:** use monotonic elapsed `ts_ms` on `TraceEvent` and Unix epoch ms on DB timestamps.

---

## 7. Worker Handoff Format (Required)

Return a concise summary with exactly these sections:
1. **Changed files:** exact paths modified/created (flag any extra file touched and why).
2. **`blood check --all-errors`:** exact tail output + timing.
3. **Single-file `--list` probe:** exact output + timing, OR exact reason skipped (e.g., cross-lane `blood check` error outside assigned files).
4. **Cross-lane blockers / follow-ups:** exact `file:line`, diagnostic, and proposed integration-owner fix.
5. **Notes / deviations:** anything unexpected discovered in the existing code (e.g., deadlocks, witness invariants, missing `pub` visibility).

---

## 8. Integration Owner Checklist (Per Wave)

1. Confirm Wave N's prerequisite contract commit printed `ok: check` before dispatching Wave N workers.
2. Assign **strictly disjoint file lists** (at most **4** parallel workers in isolated worktrees when authorized).
3. Merge completed worker diffs cleanly into the main checkout.
4. Apply any cross-lane integration fixes (e.g., `managed_adapter.blood`, `plan/turns.blood`, shared `provide` sites).
5. Run `blood check --all-errors` until `ok: check`.
6. Run affected `blood test` files **one file at a time** (never multi-directory batches, never `for` loops, never `| tail`).
7. On Wave 3 and Wave 3.5 gates, rebuild `target/libhost_blood.so` (`blood build host_blood --opt 0 --lto off --emit cdylib --emit-header target/iroh_abi.h -o target/libhost_blood.so`) and run `sakti-iroh-spike`.
8. Update [PROGRESS.md](../../PROGRESS.md) if a milestone landed, then commit the wave checkpoint before dispatching the next wave.

---

## 9. Short Dispatch Prompt Template

> Read `/home/eekrain/CODE/sakti-blood-rewrite/.agents/skills/blood/SKILL.md` and `docs/blood-rewrite/briefs/agent-runtime-eval/README.md`, then implement **<Wave/Lane Name>**.
>
> **Assigned files (edit ONLY these):**
> - `apps/host-blood/src/...`
>
> **Deliverable:**
> - <2–5 concise bullets matching `docs/exploration/agent-runtime-and-eval-sdk-plan.md`>
>
> **Follow the compiler check loop strictly:** run `cd apps/host-blood && nix develop ../.. -c blood check --all-errors` until `ok: check` (skip `--list` and hand off immediately if only cross-lane errors remain; never bump `timeout`). Return the 5-section handoff.
