# Code Mode prompt and dispatch implementation plan

**Goal** — Give every Sakti agent accurate, CodeDB-first instructions for the tools it can use, and verify that every agent-callable Sakti operation is reachable through Code Mode in its intended role.

**Architecture** — The Host owns the instructions and the per-turn tool grant. The grant determines the advertised outer tool, the prompt guide, the `api()` catalog, and the JavaScript bindings. Provider adapters carry that contract through their existing transports.

**Baseline** — [Current payload and proposed wording](../research/current-runtime-prompt-payloads.md) · [Previous tool overhaul](codemode-tools-overhaul.md)

## Scope and invariants

- Apply shared guidance to Captain, Onboarding, Specify, the Build Leader, Build Workers, Verify, and Explore whenever CodeDB is granted. Assessments and General children use their narrower grants. Delivery, Review, and Done follow their actual per-turn authority.
- The outer Sakti tool is `sakti_codemode`. Inside its async JavaScript body, call `read({ path })`, `codedb.context({ task })`, `skill.read({ name })`, and other canonical names directly. `api("codedb")` discovers a namespace. `api("codedb.context")` looks up one function.
- Support Codex app-server, Pi RPC, and Mistral Vibe ACP on their current production Code Mode routes. Keep Antigravity outside the scope of this rollout.
- Preserve user runtime/model selection, resume behavior, Project and worktree isolation, pinned Verify evidence, and human approval and merge actions. Existing provider-native capabilities such as allowed web search follow their current adapter policy.
- Prompt text guides behavior. Server-side grants, validation, scope, approval, and lifecycle checks decide whether work runs.
- Use the actual Host payload at the adapter boundary for conformance. Provider-private instruction layers are only observable if the provider explicitly exposes them. Use fixture or sanitized inputs for capture and avoid adding production prompt logging.

## Phase 1 — Map production routes and freeze the expected contract

Primary files: [Host service wiring](../../apps/host/src/services.rs), [role dispatch](../../apps/host/src/harnesses/mod.rs), [tool grant and dispatch](../../apps/host/src/toolkits/mod.rs), [tool descriptors](../../apps/host/src/toolkits/schema.rs).

- [ ] Build a route matrix from production service constructors, recording each flow, grant, Project scope, model-facing tool inventory, and expected result. Cover Captain with and without Projects, Onboarding, Specify with and without a saved revision, Build orchestration and worker messaging, Worker start and continuation, Verify and follow-up, rework, Review adjustment, merge assessment, Done, and both child presets.
- [ ] For direct-call paths, distinguish test-only branches from compiled helpers and any reachable production path. In particular, trace Verify's conditional snapshot/verdict ports, the legacy Worker adapter entry points, and the standalone `Role::Submission` path. Production assessment already uses Code Mode even when it reuses the `Submission` data type.
- [ ] Map legacy names to operations. Cover `read_review_file` → pinned `read`, `submit_review_verdict` → `verify.submit_verdict`, and the older direct tool paths for Worker, Plan, Rework and Explore wherever reachable. Keep receipt and approval semantics attached to the operation.
- [ ] Lock in provider-boundary expectations in existing fixture entry points. For a Code Mode grant, expect exactly one Sakti-owned advertised tool, and reject a direct call to a representative internal name such as `verify.submit_verdict`. On an inner Code Mode call, the same name should succeed when granted and fail in a role that lacks it.

**Exit criterion** — Every inventory row names its actual production constructor or gives the source evidence that it is fixture-only. Tool-free turns have an explicit expectation.

### Production route inventory

| Workflow | Production grant | Representative callable operation or constraint |
| --- | --- | --- |
| Captain, with and without Projects | [Captain port](../../apps/host/src/plan/codemode.rs) | `project.list`, `mission.propose`, and CodeDB only with a Project scope |
| Onboarding kickoff and follow-up | [Onboarding run](../../apps/host/src/projects/onboarding/mod.rs) | `onboarding.ready`, `onboarding.commit_existing_changes`, one isolated Project |
| Specify, Build Leader, Review adjustment, Done | [Leader bindings](../../apps/host/src/missions/specify/bindings.rs) | Grant changes by phase and authority, including saved revision and exact requested adjustment |
| Worker start and follow-up | [Worker service](../../apps/host/src/workers/codemode.rs) | `worker.complete`, `worker.message_leader`, Worker-specific worktree |
| Verify and follow-up | [Verify port](../../apps/host/src/missions/verify/codemode.rs) | `read`, `verify.commit`, `verify.diff`, `verify.submit_verdict` under reviewed pins |
| Rework | [Rework binding](../../apps/host/src/missions/specify/rework_port.rs) | `work_slice.propose_rework`, `work_slice.report_scope_hold` |
| Merge and Worker recovery assessments | [Assessment port](../../apps/host/src/toolkits/codemode/assessment.rs) | The single advisory submission granted to the assessment |
| Explore and General | [Child dispatch](../../apps/host/src/toolkits/subagents.rs) | Scoped read and optional CodeDB for Explore, no workspace tools for General |

The direct snapshot Verify grant and older Plan, Explore and Rework branches in the shared toolkit are fixture paths. The standalone Onboarding submission grant has been removed. The separate legacy Worker adapter entry point remains available to its standalone callers. Production Workers are selected by the Code Mode-only service constructor.

## Phase 2 — Unify tool inventory, declarations, and dispatch

Primary files: [Code Mode registry](../../apps/host/src/toolkits/codemode/mod.rs), [port](../../apps/host/src/toolkits/codemode/port.rs), [supervisor](../../apps/host/src/toolkits/codemode/supervisor.rs), [declarations](../../apps/host/src/toolkits/codemode/declarations.rs), [registry tests](../../apps/host/src/toolkits/codemode/tests.rs).

- [ ] Extend existing registry tests to expose the present one-way check between domain `names()` and `docs()`. A grant with a name but no schema must fail configuration. A document with no callable binding, a duplicate, a collision with a core name, or a mismatched namespace must also fail. Include a valid core tool, a valid domain tool, and a scope where each is deliberately absent.
- [ ] Reuse the existing registry and domain dispatcher. Resolve the visible tool set once from role, Project scope, and authority. Use the resulting names and schemas for the outer descriptor, guide, `api()`, and the supervisor's JavaScript bindings. Keep dynamic approval and state checks in dispatch even if the catalog snapshot is valid.
- [ ] Keep one canonical schema and tutorial for each operation. Use current registered argument shapes. For example, Verify inspection selects a Project with `project`, while each submitted finding carries `project_id`. CodeDB selects via `project` when necessary. The bridge alone maps `codedb.context` to `codedb_context`.
- [ ] Test optional or absent access. Zero-Project Captain can see granted coordination tools but has no CodeDB. Explore can inspect assigned evidence but cannot delegate or mutate. General has no workspace tools. Verify sees only its pinned read and review operations. A Worker can call its scoped completion tool but cannot request Build approval. Confirm no phantom functions in inline declarations, reserved namespaces, or generated examples.

**Exit criterion** — The visible callable names, schemas and dispatched bindings agree for every matrix row. A newly added tool cannot appear as an undocumented callable or a documented name with no binding.

## Phase 3 — Ship the shared CodeDB-first prompt

Primary files: [guide rendering](../../apps/host/src/toolkits/codemode/declarations.rs), [grant prompt assembly](../../apps/host/src/toolkits/codemode/port.rs), [standing role prompts](../../crates/runtime-contract/src/prompts.rs), [Onboarding role and turn](../../apps/host/src/projects/onboarding/mod.rs), [Verify policy](../../apps/host/src/missions/verify/review.rs).

- [ ] Use the [agreed instruction and call examples](../research/current-runtime-prompt-payloads.md#shared-instruction-for-indexed-projects). Teach the outer JSON shape once and name callable functions inside the JavaScript. An indexed grant's first exploration example executes `codedb.context` with a concrete task. Follow with targeted reads and teach `codedb.explain` and `codedb.callpath` for narrower questions.
- [ ] Render a single-Project example without a Project argument and a multi-Project example using the granted Project identifier. A grant without CodeDB gets examples using its real tools, including discovery-only examples where that fits. Preserve direct reads for exact known files, `ls` for exact directory contents, and `find` or `grep` for literal lookups or index gaps.
- [ ] Align role-specific text with the shared guide. Remove competing generic tool-opening sequences and wildcard spellings from active instructions. Keep Onboarding's research, conversation, user confirmation, and review steps. Keep Worker and Leader task boundaries. Verify's guide must show pinned inspection before a single verdict submission and distinguish a finding from a pass.
- [ ] Test the assembled prompt, not just individual constants. Use role fixtures with zero, one, and multiple Projects. Validate the example JavaScript against the granted tool names and run representative examples through the real supervisor. Check that unavailable tool names do not appear as executable examples.

**Exit criterion** — Every scoped role with CodeDB receives the same truthful preference and a callable example. A role without CodeDB receives no instruction to call it.

## Phase 4 — Make instruction delivery explicit across providers

Primary files: [shared turn payload](../../apps/host/src/harnesses/turn.rs), [Host dispatch](../../apps/host/src/harnesses/mod.rs), [Pi RPC](../../apps/host/src/harnesses/providers/pi/session.rs), [Codex app-server](../../apps/host/src/harnesses/providers/codex/mod.rs), [ACP](../../apps/host/src/harnesses/acp/session.rs).

- [ ] Keep stable role guidance separate in the Host assembly from the current grant, required skills, Project evidence, history, and user task. Mark evidence as data. Preserve required skill bodies and optional skill name/description discovery in their existing positions relative to authority and task information.
- [ ] Ship the per-turn grant and CodeDB guidance through the existing portable text item on all three adapters. Keep the provider defaults. Use a native instruction field for standing role guidance only where the installed adapter supports it on both fresh and resumed sessions. For Pi's existing Onboarding override, consolidate overlapping role text and test that research and confirmation requirements still arrive. If native delivery is unavailable, send the standing role once with the portable instruction item. A rejection after a turn is dispatched must never trigger a second prompt.
- [ ] Add capture assertions to existing protocol fixtures. Compare the decoded instruction content, ordered evidence/history/user content, and tool declarations immediately before the provider call. Check that standing and current guidance appears once per outbound turn, and that subsequent turns use the current grant rather than stale instructions from resume. Keep this evidence in fixture assertions rather than persisting additional live prompt bodies.
- [ ] Check envelope bounds using representative required skills, prior exchanges, and multi-Project scope. Preserve existing failure behavior when the payload exceeds a documented bound.

**Exit criterion** — Codex, Pi, and Vibe fixtures prove the complete Sakti-owned payload on fresh and resumed/follow-up turns. The fallback path works for ACP without a native system prompt field.

## Phase 5 — Retire direct-call workflow routes after parity

Primary files: [toolkit dispatch](../../apps/host/src/toolkits/mod.rs), [tool schema](../../apps/host/src/toolkits/schema.rs), [Verify transport selection](../../apps/host/src/missions/verify/review.rs), [Worker route selection](../../apps/host/src/workers/execution/dispatch.rs).

- [ ] Move fixture coverage for pinned reads, verdict receipts, proposals, Worker control, and recovery to the equivalent Code Mode paths before removing superseded direct tool exports. Keep shared domain operations, typed validators, and useful fixture scenarios.
- [ ] Remove or narrow superseded workflow constructors after checking production callers and standalone test consumers from Phase 1. Production workflow dispatch should require its intended Code Mode grant. Missing adapters, rejected grants, and failed index preparation should produce their normal error rather than a legacy tool fallback.
- [ ] Exercise the real approval broker with the migrated paths. Verify that Onboarding and applicable Leader turns resume after approval, stale approval IDs cannot dispatch work, and narrowed Build permissions still take precedence. Verify that review receipts remain bound to the exact pinned candidate and that tool responses cannot self-authorize a transition.

**Exit criterion** — Direct legacy names are absent from production Sakti workflow tool inventories. Their business behavior is covered through Code Mode, including failure and recovery cases.

## Phase 6 — Verify and document the shipped contract

- [ ] Run the focused Host suites. They cover the reusable supervisor, provider transports, role-specific bindings, approval handling, and integrated workflow transitions.

```sh
nix develop -c forge test --fast --locked -p sakti-host \
  --test codemode_supervisor_and_bridges --test codemode_captain_verify_subagents \
  --test codemode_bash_and_approvals --test onboarding_codemode \
  --test unified_mission_leader --test worker_codemode
```

- [ ] Run the workspace checks. Expect a zero exit status and report any intentionally ignored cases by name.

```sh
nix develop -c forge fmt --all -- --check
nix develop -c forge test --fast --locked --workspace
nix develop .#cargo -c cargo-clippy clippy --locked --workspace --all-targets -- -D warnings
nix develop -c forge build --locked -p sakti-host
SAKTI_SMOKE_HOST_BIN="$PWD/target/debug/sakti-host" scripts/smoke-host.sh
```

- [ ] Exercise a fresh Captain conversation, an Onboarding conversation, and a small Mission from Specify through Worker and pinned Verify using disposable Projects. The deterministic fixtures must drive all three provider transports. For live provider acceptance, record the selected runtime/model, observed CodeDB call, fallback behavior when relevant, and whether the tool receipt reached the model. A provider may choose a different legitimate first action. Test guide delivery deterministically and report observed model choices separately. Use configured models and credentials for live checks only with authorization.
- [ ] Update the [payload report](../research/current-runtime-prompt-payloads.md) with the shipped instructions, canonical examples, and actual fresh/resume payload placement. Identify removed routes using the Phase 1 inventory. Keep provider-private text explicitly outside the report's evidence.

**Release condition** — Every agent-callable Sakti operation in production passes through the grant and Code Mode supervisor. The documented scopes and schemas match what each tested adapter exposes. Users can follow the trace from prompt to tool call to receipt without guessing a tool name.
