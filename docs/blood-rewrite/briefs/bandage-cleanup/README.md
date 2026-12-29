# Shared Worker Guide — `bandage` Repo-Wide Cleanup Waves

This cleanup eliminates the remaining **121 errors** (`unused-function`, `unused-type`, `unused-const`), **unused-service / unused-variant / unused-field**, **47 `duplicate-function` groups**, and **1 `namespace-cycle`** reported by `bandage 0.2.2` across `apps/host-blood/src/`.

Prior cleanup completed (already committed):
- `50d09a44` — `src/agents/runtime/` + `src/evals/` (0 errors, net `-192` LOC)
- `5a1f7e68` — `src/harnesses/providers/` + shared leaf [json.blood](../../../../apps/host-blood/src/util/json.blood) (0 errors, net `-503` LOC)
- Current working tree (awaiting commit after verification): `workflow_tests.blood` FK fix, `src/util/time.blood`, `json_opt_{str,u64,bool}`, `runner.blood` `prepare_tool_call`/`finish_tool_call`, `adapter_error_code`, and provider `unused-variant`/`unused-field` cleanup.

> **Mandatory worker startup (every lane, every wave):**
> 1. Read `.agents/skills/blood/SKILL.md`. If absent in an isolated worktree, read `/home/eekrain/CODE/sakti-blood-rewrite/.agents/skills/blood/SKILL.md`.
> 2. If `blood check --all-errors` prints `ok: check` and `blood test --list` hangs or errors inside a dependency package, read `.agents/skills/blood-troubleshoot/SKILL.md` immediately.
> 3. Start directly from your lane brief's exact `file:line` target list. Do not scan unrelated directories or `/nix/store`.

---

## 1. Wave Topology (Strictly Disjoint File Lists)

Wait for the integration owner to confirm the prerequisite wave is committed and `blood check --all-errors` prints `ok: check` before dispatching each wave.

| Wave | Brief | Assigned Scope | Targets |
| --- | --- | --- | ---: |
| **1A** | [wave-1a-transport.md](wave-1a-transport.md) | `apps/host-blood/src/transport/**` | 44 |
| **1B** | [wave-1b-toolkits.md](wave-1b-toolkits.md) | `apps/host-blood/src/toolkits/**` | 64 |
| **1C** | [wave-1c-skills-harnesses.md](wave-1c-skills-harnesses.md) | `apps/host-blood/src/{skills,harnesses,bootstrap,plan}/**` (excluding `harnesses/providers/**` unless named) | 17 |
| **1D** | [wave-1d-workers-projects.md](wave-1d-workers-projects.md) | `apps/host-blood/src/{workers,projects,agents,db,conversations,evals}/**` | 12 |
| **2A** | [wave-2a-missions-specify.md](wave-2a-missions-specify.md) | `apps/host-blood/src/missions/specify/**` | 11 |
| **2B** | [wave-2b-missions-work-build.md](wave-2b-missions-work-build.md) | `apps/host-blood/src/missions/{work_slices,build,delivery}/**` | 13 |
| **2C** | [wave-2c-missions-rest.md](wave-2c-missions-rest.md) | `apps/host-blood/src/missions/{approval,integration,merge,verify,lifecycle}/**`, `merge_assessment_owner.blood`, `workspace_views.blood` | 6 |
| **3** | [wave-3-duplication.md](wave-3-duplication.md) | Cross-domain `duplicate-function` (47 groups) + `namespace-cycle` (1) — **run after Waves 1 & 2 merge** | 48 |

### Shared Leaf Helpers Already Available (Zero Host Dependencies)
Use these instead of introducing new local copies:
- [apps/host-blood/src/util/json.blood](../../../../apps/host-blood/src/util/json.blood) (`namespace host_blood.util`):
  - `json_kind(c) -> Option<std.json.Kind>`
  - `json_field(c, key) -> Option<std.json.Cursor>`
  - `json_opt_str(c, key) -> Option<str>`
  - `json_opt_u64(c, key) -> Option<u64>`
  - `json_opt_bool(c, key) -> Option<bool>`
  - `json_next_field(mut c) -> Option<std.json.Field>`
  - `json_next_elem(mut c) -> Option<std.json.Cursor>`
  - `json_unique(c) -> bool`
  - `has_control_char(value: str) -> bool`
- [apps/host-blood/src/util/time.blood](../../../../apps/host-blood/src/util/time.blood) (`namespace host_blood.util`):
  - `remaining_ns(deadline: u64) -> u64 needs { std.sys.Clock }`
- [apps/host-blood/src/agents/runtime/runner.blood](../../../../apps/host-blood/src/agents/runtime/runner.blood):
  - `host_blood.agents.runtime.adapter_error_code(error: AdapterError) -> str`
- [apps/host-blood/src/agents/catalog.blood](../../../../apps/host-blood/src/agents/catalog.blood):
  - `host_blood.agents.working_directory_usable(cwd: str) -> bool needs { std.sys.Fs }`

---

## 2. Deletion Safety Rules (Mandatory)

`bandage` is static reachability analysis — it is **very** accurate for dead code, but follow these rules before deleting any symbol:

1. **Always `rg` before deleting:** verify the symbol has zero references outside its own definition (or only dead siblings in the same lane).
   ```sh
   rg -n '\b<symbol>\b' apps/host-blood/
   ```
2. **Watch for wire/schema/API traps:**
   - **Never delete `@export` functions**, ABI symbols, or FFI declarations.
   - **Never delete fields of `@derive(std.Json)` structs** that define a live wire contract with `deny_unknown_fields`, unless the entire struct is unused.
   - **Be cautious with `*_SQL` constants:** many became unused after moving DDL/queries inline or into `migrations/NNNN_*.sql`. Confirm the SQL string is not referenced in Rust/Python/tests before deleting.
   - **Be cautious with `*_wire` / `*_route` / `*_dispatch` functions:** confirm the route is now served by the Hono-style `routes.blood` router rather than accidentally dropped from dispatch. If a route looks genuinely missing, **do NOT delete it** — flag it in Section 5 ("Notes / deviations").
   - **Do NOT touch `test-only-definition` items** in Waves 1–2 (many are intentional Rust parity helpers exercised by `*_tests.blood`).
   - **Do NOT touch `unbuilt-variant` items** without explicit integration-owner approval (many represent policy modes like `CodexPolicy.Unrestricted` or `PiLaunchMode.{LegacyAcp, WorkerRpc}`).
3. **If deleting a function leaves a helper, type, or const unused in the same file**, remove the newly-dead sibling in the same pass — **only** inside your assigned files.
4. **Never change behavior.** For `unused-field` on a live struct, remove the field (and its struct-literal initializers inside your assigned files) **only** if computing its value has no side effects. If initializers live outside your assigned files, skip it and list those exact `file:line` sites in Section 4.
5. **No `python3` in bare bash:** use `nix develop -c python3 -B` if you ever need Python, or prefer `edit_file`.

---

## 3. Hard Boundaries & Build Limits

1. **Edit ONLY files inside your lane's assigned scope.** Do not touch `package.blood`, `package.lock`, `migrations/`, `src/db/` (except Lane 1D if explicitly listed), or another lane's files.
2. **Prohibited commands for workers:**
   - No direct `cargo check`, `cargo build`, `cargo test`, or `cargo nextest`.
   - No full test suites, multi-directory `blood test`, `for` loops over test files, or piping slow commands through `| tail`.
   - Never run `git commit` or `git push`.
3. **One Blood build/test process per checkout** (isolated worktrees may run their own `blood check --all-errors`).
4. **Never bump `--list` timeouts.**

---

## 4. Verification Loop (Compiler-First, Stop-and-Report)

1. **Check references & edit** your assigned files.
2. **Run `bandage` on your assigned directory (fast, read-only):**
   ```sh
   bandage --fail-on never apps/host-blood/src/<your-dir> | grep -E '^(error |warn |[0-9]+ errors)'
   ```
   Confirm your targeted `error unused-*` items are gone (and explain any intentionally kept item in Section 5).
3. **Run `blood check --all-errors` in your worktree:**
   ```sh
   cd apps/host-blood && nix develop ../.. -c blood check --all-errors
   ```
   - Fix all diagnostics inside your assigned files until `ok: check`.
   - **Stop-and-report rule:** if the **only** remaining `blood check` errors are in files outside your assigned scope, **skip `--list` and hand off immediately** with the exact error output.
4. **Optional single-file `--list` probe (ONLY when `blood check --all-errors` prints `ok: check`):**
   ```sh
   cd apps/host-blood && time timeout 90 nix develop ../.. -c blood test <one-touched-test-file> --list
   ```
   (Skip if your lane did not touch any test file or its tests are unchanged.)

---

## 5. Worker Handoff Format (Required)

Return a concise summary with exactly these 5 sections:
1. **Changed files:** exact paths modified/created (and `git diff --shortstat`).
2. **Removed vs kept:** count of targeted items deleted, plus any item intentionally kept and why (`missing route`, `side effect`, `cross-lane caller`, `wire struct`).
3. **`blood check --all-errors`:** exact tail output + timing.
4. **Cross-lane blockers / follow-ups:** exact `file:line` and needed integration-owner edit (e.g., struct-literal initializers outside your lane).
5. **Notes / deviations:** anything unexpected (e.g., dead routes discovered, `bandage` false positives, new dead helpers revealed).

---

## 6. Integration Owner Checklist (Per Wave)

1. Confirm previous wave + prerequisite commit is green (`ok: check`) before dispatching.
2. Dispatch up to **4 parallel workers** in isolated worktrees (OpenCode DeepSeek `wireloop/deepseek-v4.1-flash-1214` or assigned model) with **strictly disjoint** lane briefs.
3. Integrate worker diffs into the main checkout and apply any Section 4 cross-lane edits.
4. Run `blood check --all-errors` until `ok: check`.
5. Run affected `blood test` files **sequentially** (one file at a time — remember `sql.sqlite.Open` enables `foreign_keys = ON`).
6. After Wave 2 (and again after Wave 3), rebuild `apps/host-blood/target/libhost_blood.so`, run `sakti-iroh-spike`, run `bandage --fail-on never apps/host-blood/src`, and commit the wave checkpoint.

---

## 7. Short Dispatch Prompt Template

> Read `/home/eekrain/CODE/sakti-blood-rewrite/.agents/skills/blood/SKILL.md`, `docs/blood-rewrite/briefs/bandage-cleanup/README.md`, and `docs/blood-rewrite/briefs/bandage-cleanup/<lane-brief>.md`, then execute **<Wave Lane Name>**.
>
> **Follow the deletion safety rules and compiler-first check loop strictly.** Edit ONLY your assigned files, never commit/push, and return the 5-section handoff.
