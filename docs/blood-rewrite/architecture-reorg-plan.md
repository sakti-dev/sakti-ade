# Blood Host Architecture Reorganization Plan

Status: Approved to execute (starting with Wave 1).
Base revision: `7a14d101` (`blood-rewrite`).

## Goal

Reorganize `apps/host-blood/src/` along two clean, orthogonal axes matching [GLOSSARY.md](../../.agents/references/GLOSSARY.md) without changing external wire contracts, SQLite table names, or runtime behavior:

1. **Shared infrastructure & role specs** flow strictly downward (`util/` → `contracts/` → `agents/` / `permissions/` / `recovery/`).
2. **Workflow domains** stay grouped by durable lifetime and Transition Gate ownership (`captain/`, `missions/` including `missions/workers/`, `projects/onboarding/`).

```text
apps/host-blood/src/
├── captain/        # Global planning & Exploration (renamed from plan/)
├── missions/       # lifecycle, approval, specify, build, work_slices, workers/, verify, integration, merge, delivery
├── projects/       # Registered Projects & Project Onboarding
├── agents/         # providers, capabilities, roles/ (RoleSpec + TraceSink + run_traced_agent)
├── permissions/    # Shared Permission Mode policy, consent store, guarded dispatch & restricted launch
├── recovery/       # Shared Resume All notices, adviser dispatch & assessment owner
├── toolkits/       # Code Mode, workspace, subagents, scripts
├── conversations/  # feed, journal, context_capture
├── skills/         # SKILL.md loader & workflows
├── transport/      # Iroh/HTTP wire adapters
├── contracts/      # Pure leaf types: PermissionMode, AgentRole, ToolkitRole, CapabilityCatalog
├── db/             # SQLite helpers
└── util/           # Pure leaf helpers: git_guard_*, sha256_hex, hex_bytes, is_full_oid, valid_uuid*, now_ms
```

## Non-Negotiable Constraints

- Zero behavior changes: preserve public JSON shapes, error codes, HTTP/Iroh routes, and SQLite table names (`plan_turns`, `explorations`, `captain_identity`, `worker_recovery_notices`, etc.).
- **Git guard fidelity:** `git_guard_base` / `git_guard_offline` / `git_guard_probe` must never flip caller-specific flags (`core.quotePath=true` vs `false`, `core.attributesFile=/dev/null`, `core.excludesFile=/dev/null`, `core.untrackedCache=false`, `core.splitIndex=false`, `--literal-pathspecs`, `commit.gpgSign` casing where checked).
- **Blood `0.0.25` trap:** Never name a production file `*_spec.blood` (`blood build` excludes it from cdylib builds). Use `role_registry.blood` / `role_presets.blood`.
- **ADR-0009 continuity:** Preserve all `context_capture.blood` raw trace open/prompt/delta/close semantics verbatim behind `TraceSink`.
- **ADR-0006 scope:** Renaming `plan/` → `captain/` is source-only and preserves Captain's global scope.
- **Verification rule:** Every wave ends with `blood check --all-errors` (`ok: check`), targeted sequential `blood test` runs, `libhost_blood.so` cdylib rebuild + `sakti-iroh-spike`, and `bandage` delta check.

---

## Wave 1 — Pure Leaf Helpers (`src/util/`)

Eliminate cross-domain copy-paste and upward `now_ms()` cycle edges before moving any modules.

**Integration-owner starter (already in `src/util/git.blood`):**
- `git_guard_base(mut cmd)` — 5 flags common to all 26 files (`--no-pager`, `--no-lazy-fetch`, `--no-replace-objects`, `-c core.hooksPath=/dev/null`, `-c core.fsmonitor=false`)
- `git_guard_offline(mut cmd)` — adds `-c protocol.allow=never`, `-c maintenance.auto=false`
- `git_guard_probe(mut cmd)` — adds `-c gc.auto=0`, `-c submodule.recurse=false`, `-c commit.gpgsign=false`
- `sha256_bytes_hex(bytes: [u8]) -> str`
- `hex_bytes(bytes: [u8]) -> str`

**Parallel lanes (100% disjoint paths):**
- **Wave 1A (`wave-1a-missions.md`):** `apps/host-blood/src/missions/**`
- **Wave 1B (`wave-1b-workers-agents-conv.md`):** `apps/host-blood/src/workers/**`, `apps/host-blood/src/agents/**`, `apps/host-blood/src/conversations/**`
- **Wave 1C (`wave-1c-plan-projects-skills.md`):** `apps/host-blood/src/plan/**`, `apps/host-blood/src/projects/**`, `apps/host-blood/src/skills/**`
- **Wave 1D (`wave-1d-toolkits-transport.md`):** `apps/host-blood/src/toolkits/**`, `apps/host-blood/src/transport/**`

**Integration-owner closeout:**
- Remove `strip_trailing_newline` from `src/util/text.blood` once Wave 1B & 1D finish migrating the 2 remaining files (`workers/checkpoint.blood`, `toolkits/workspace/pinned_scan.blood`) onto `host_blood.util.without_final_newline`.
- Check if `plan.now_ms()` and `onboarding.now_ms()` have zero remaining callers outside tests; keep as thin 1-line delegates only if external tests still call them directly (or delete if unused).
- Verify `blood check --all-errors`, targeted tests per lane, `libhost_blood.so` + `sakti-iroh-spike`, and `bandage` report.

**Expected Wave 1 wins:**
- 26 `core.hooksPath=/dev/null` blocks reuse `git_guard_{base,offline,probe}`
- ~16 `*_hex_lower` / `*_sha256*` clones collapse onto `sha256_hex` / `sha256_bytes_hex` / `hex_bytes` / `std.enc.hex_32`
- ~12 `*_valid_oid` / `*_full_oid` clones collapse onto `is_full_oid`
- ~24 `*_uuid` clones collapse onto `valid_uuid` / `valid_uuid_v4_exact` (preserving exact case/version semantics!)
- Upward `now_ms()` cycle edges removed from `workers/graph_chat_store.blood`, `conversations/context_capture.blood`, `missions/specify/*`, `transport/*`

---

## Wave 2 — Leaf Contracts (`src/contracts/`) & `agents/capabilities.blood`

Break `plan ↔ workers` and unify the 3 identical permission-mode enums.

1. Create `apps/host-blood/src/contracts/` (pure leaf namespace, zero upward imports):
   - Move single canonical `PermissionMode` (`AskForApproval`, `AcceptEdits`, `FullAccess`) + `permission_mode_label` / `permission_mode_from_label`.
   - Delete duplicates: `workers.CapabilityMode`, `missions.delivery.PermissionMode`, `projects.onboarding.PermissionMode`.
   - Move `CapabilityCatalog`, `ProviderCapability`, `ModeCapability`, `Enforcement`, `Resume`, `CatalogError` if needed to avoid `transport/agents` → `workers` edge.
2. Move provider capability readiness (`vibe_runtime_ready`, `restricted_runtime_ready`, `running_vibe_capability`, `production_vibe`, `pi_model_inventory`, `capability_catalog`) to `src/agents/capabilities.blood`.
3. Update all consumers across `plan/`, `missions/`, `workers/`, `projects/onboarding/`, `toolkits/codemode/`, `transport/`.
4. Verify cdylib + `sakti-iroh-spike` + `bandage arch` (expect significant shrink in the 21-namespace SCC knot).

---

## Wave 3 — Shared Role Seam (`agents/roles/` + `TraceSink` + `run_traced_agent`)

Mirror `ProviderSpec` along the role axis and eliminate the 10 repeated raw-trace + `AgentObserver` shells.

1. Create `src/agents/roles/role_registry.blood` (NOT `*_spec.blood`!):
   - `RoleSpec` consolidating `AgentRole` defaults (`LoopPolicy`, `allowed_tools`, `withheld_tools`, `shell_allowed`, timeout, selection slot, wire `ToolkitRole` mapping).
2. Add a small `TraceSink` service seam in `src/agents/runtime/` + `run_traced_agent(spec, hooks)` helper absorbing:
   - `Adapter.start` + `defer Adapter.close`
   - `record_started_acp_input`, `open_raw_trace`, `record_raw_prompt`, text delta updates, completed/interrupted raw trace close
   - Default no-op observer behavior so roles only override hooks that differ.
3. Implement SQLite `TraceSink` adapter over `conversations/context_capture.blood` (keep `context_capture.blood` on `util.now_ms()`).
4. Migrate all 10 role callers (`specify/run`, `verify/{review,multi_verify,initial_run,follow_up_run}`, `workers/run`, `transport/plan/{plan_wire,plan_exploration_runtime}`, `transport/projects/onboarding_wire`, `toolkits/subagents/dispatch`).

---

## Wave 4 — Cohesive Domain Moves

Once cross-role helpers, contracts, and capabilities are lifted out, zero non-Mission callers remain for `workers/` execution:

1. Extract `src/permissions/` from `workers/{permission_*,restricted_*}.blood` (shared by Leader, Worker, Onboarding, and `toolkits/scripts/runs.blood`).
2. Extract `src/recovery/` from `workers/{recovery_*,assessment_owner}.blood` (shared Resume All notices, adviser dispatch, assessment owner).
3. Move remaining Claim executor (`contract`, `run`, `worktree`, `coordination`, `checkpoint`, `chat`, `graph_chat_store`, `attempt_details/`) to `src/missions/workers/`.
4. Rename `src/plan/` → `src/captain/` (source-only namespace rename; SQLite tables & wire routes stay unchanged).
5. Rebuild `libhost_blood.so`, run `sakti-iroh-spike`, run full targeted suite + `bandage arch` + update `docs/blood-rewrite/MAP.md` & `PROGRESS.md`.
