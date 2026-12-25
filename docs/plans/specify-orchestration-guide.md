# Specify Orchestration Guide and Validation Implementation Plan

**Goal.** A Leader saves one Mission specification and a set of reviewable documents that work for Sequential, DAG, and Max Parallel. Sakti catches missing work and unsatisfied dependencies before the user approves a plan and tells the Leader how to fix them.

**Architecture.** The Host ships a short core guide with Specify and serves detailed examples through the existing Code Mode tutorials. The saved specification carries a structured deliverable contract. Each mode maps its steps to that contract, and the Host validates the mapping before publishing the preview and again at the approval boundary.

**Stack.** Rust protocol, Runtime Contract Markdown, Host SQLx persistence, Code Mode, and the existing NSH orchestration preview.

## Behavior to preserve

1. The Leader investigates the repository, discusses scope, and saves the technical spec plus any workflow documents with `specify.propose`. The primary specification stays authoritative. Attach distinct tickets, diagrams, or other evidence. A canonical spec produced by a workflow can be referenced from the primary spec when it adds value. Give each document a clear purpose.
2. The Leader asks the user to confirm the saved scope before discussing how to execute it. It checks the real provider and model IDs through `provider.list` when planning agents. Staged tool receipts remain distinct from Host-confirmed saved revisions.
3. `specify.submit` stages compact previews for all three modes against one saved revision. Changing the selection in the UI uses the saved preview for that mode. It needs no model turn. Each preview ends with independent Verify.
4. The user approves a specific mode and submission. The Leader writes detailed handoffs only for that approved mode. Sequential launches one fresh Builder with the approved ordered checklist. DAG launches Work Slices. Max Parallel prepares and checks the shared contract before the Workers start.
5. Preserve approved provider selections, Project membership, worktree routing, the Build approval compare-and-set, and the reviewed Contract Freeze check. The current Max Parallel check supports single-Project Missions. Existing runtime recovery, retry and permission rules apply.

## Inspiration and source of truth

- [Orca discovery stub](/tmp/orca/skills/orchestration/SKILL.md:50) and [version-matched guide handler](/tmp/orca/src/cli/skills/skill-guide-get.ts:137) show how to ship concise instructions with the runtime and expose detail when needed. [Orca dispatch refusal](/tmp/orca/src/shared/orchestration/orchestration-dispatch-refusal-contract.ts:48) shows how to include a next action in a failure.
- [T3 Code provider instructions](/tmp/t3code/packages/provider-core/src/server/orchestrationInstructions.ts:20), [provider instruction tests](/tmp/t3code/packages/provider-core/src/server/orchestrationInstructions.test.ts:19) and [dispatch enforcement](/tmp/t3code/apps/server/src/mcp/delegatedTaskModes.ts:39) inform short standing guidance, runtime-independent delivery, and server-side checks.
- [Sakti Specify role](/home/eekrain/CODE/sakti-code-new/crates/runtime-contract/prompts/roles/specify.md:15), [submit guide](/home/eekrain/CODE/sakti-code-new/crates/runtime-contract/prompts/tools/leader/specify-submit.md:1) and [orchestration protocol](/home/eekrain/CODE/sakti-code-new/crates/protocol/src/orchestration.rs:242) define the product flow. Orca and T3 Code have different execution models. The three Sakti modes and their approval semantics come from Sakti.

## Contract to freeze before delegation

Names below are proposed wire names. The integration owner checks every caller when freezing them.

| Payload | Addition | Meaning |
| --- | --- | --- |
| `SpecificationContent` | `deliverables?: Deliverable[]` | Revision-owned structured work covered by the spec. |
| `Deliverable` | `{id, title, project_id, requires, reference_ids}` | One inspectable result with intrinsic prerequisites and references to its reviewable documents. |
| `OrchestrationModes` | `coverage?: {seq, dag, max}` | Each mode maps Build step IDs to ordered deliverable ID arrays. Verify has no entry. The checked coverage persists with the immutable submission. |

Use existing graph bounds as a baseline. Allow up to 64 deliverables, 64 ASCII letters/digits/underscores/hyphens per ID, 128 UTF-8 bytes per title, and at most 32 distinct prerequisites and 16 distinct reference IDs per deliverable. Existing reference and payload limits still apply. Require unique IDs, nonempty trimmed titles, actual Mission Project IDs, existing saved reference IDs, and an acyclic `requires` graph. Scope a result to the Project that owns it. Cross-Project prerequisites can point to a result owned by a different Mission Project.

The optional wire fields allow old records and established clients to deserialize. A fresh Leader submission requires a saved contract and coverage. A legacy revision can be upgraded by saving a new revision with the same reviewed Markdown and references plus its contract. Existing persisted submissions, approvals, and launch receipts retain their existing execution path. An invalid new submission cannot supersede a valid one. Content-only or reference-only revision paths must preserve valid existing contract data and reject dangling references atomically. Removing a referenced document requires a matching change to the deliverable. Include coverage in the existing submission replay comparison.

Every Build step names at least one deliverable and every deliverable appears exactly once per mode. The ordered IDs inside one step make prerequisites within that step explicit. Across steps, every prerequisite must appear in an earlier Sequential todo or a transitive DAG/Max ancestor. A Work Slice or Freeze can produce only deliverables owned by its Project. Sequential uses the existing Mission workspace scope. Final Verify must run after all Build work, using the existing structural check. It reviews the integrated implementation against the saved acceptance criteria.

Example using the shared Host builder Mission.

| Deliverable ID | Requires | Result |
| --- | --- | --- |
| `callable-builder` | — | Minimal compiling production builder with callable inputs and selection errors. |
| `captain-migration` | `callable-builder` | Captain integration with continuity and proposal checks passing. |
| `verify-migration` | `callable-builder` | Verify integration with pinned review target, authority and verdict checks passing. |
| `managed-build-migration` | `captain-migration`, `verify-migration` | Managed Build integration and recovery checks passing. |

- **Sequential** assigns the four results to ordered todos in one Builder, then runs independent Verify.
- **DAG** can put the callable builder and Captain migration in one slice, run Verify migration after that slice, then run Managed Build and final Verify. It can also split out the builder if that gives a better regular DAG.
- **Max Parallel** places the callable builder in Contract Freeze only if the frozen production seam and the reviewed check provide what the migrations need. Captain and Verify migrations can then run in parallel. Their acceptance gates still precede Managed Build and final Verify. If a regular DAG already exposes the same concurrency, the Leader explains the tradeoff and retains the user's choice. An extra gate alone is no evidence of a faster plan.

## Work packages

Each worker gets its package, the frozen contract above, and the relevant paths. The integration owner integrates in dependency order, owns shared edits, and runs compilation. Each worker supplies a focused diff with test cases and returns after its assigned package.

### A. Built-in guide and capability-aware delivery

**Owns** `crates/runtime-contract/prompts/roles/specify.md`, a new `crates/runtime-contract/prompts/skills/orchestration/` directory, `crates/runtime-contract/prompts/tools/leader/{specify-propose,specify-submit,orchestration-launch}.md`, and the exports/tests in `crates/runtime-contract/src/prompts.rs` and `src/prompts/tools.rs`. Coordinate the exported tutorial text with B2.

- [ ] Add a prompt test for eligible Specify turns and approved launch turns. Assert that the Specify prompt contains the short core before drafting, that the approved launch asks for the approved step IDs, and that detailed previews are reachable through the matching live tutorial.
- [ ] Add `core.md`, `planning.md`, and `handoff.md`. Keep one running example with all three previews. Explain intrinsic dependencies, what each step delivers, when a freeze can replace a dependency, how to check it, and how to recover from a rejected mapping. Explain the pinned-base and Mission-worktree script sources using the current tool contract.
- [ ] Include the core in the existing Specify standing prompt builder and expose the longer sections through `api("specify.submit")` and `api("orchestration.launch")`. Keep schemas and argument examples at the relevant tool. Use the established prompt delivery and reinjection paths, including ACP fallback. The built-in guide is available with zero managed skills and complements project-selected skills such as `to-spec` and `to-tickets`.
- [ ] Test scope and wording using the actual rendered prompt, including resumed sessions with existing delivery semantics. Assert that unrelated roles receive no orchestration tutorial text through their catalogs.

### B1. Typed contract and graph validation

**Owns** `crates/protocol/src/specify.rs`, `crates/protocol/src/orchestration.rs`, and protocol tests. The integration owner handles mechanical callers of changed structs outside this package.

- [ ] Add positive and negative JSON fixtures before implementation. Cover legacy decoding, duplicate/unknown IDs, cycles, invalid references and Project IDs, empty or missing step mappings, duplicate or omitted results, same-step order, transitive prerequisites, branching Max Parallel, and a valid graph with no Max Parallel speedup.
- [ ] Add the wire fields with legacy decoding. Implement pure validation receiving the saved deliverables, Mission Projects, and saved reference IDs. Keep structural graph validation and reuse its dependency information. Return mode, step ID, deliverable ID and prerequisite ID where known.
- [ ] Freeze stable codes including `deliverables_required`, `coverage_required`, `deliverable_unassigned`, `deliverable_duplicate_assignment`, `deliverable_wrong_project`, and `deliverable_prerequisite_unsatisfied`. Define deterministic mode and step order for first failure. Include a typed result B2 can turn into a recoverable tool receipt.

### B2. Host save, submit and approval

**Owns** `apps/host/src/missions/specify/{mod,context,store,bindings,http}.rs` and `apps/host/tests/specify_service.rs`. Starts after B1's wire and validation interface lands. Existing structured documents and mode previews already serialize in revision/submission payloads. Verify storage before proposing a migration. Keep the Client projection compatible with additive fields.

- [ ] Extend the service fixtures to save documents and deliverables together, reject dangling references without changing the revision, publish three valid previews, and prove malformed mappings create no new submission. Assert a corrected call can later succeed against the same revision.
- [ ] Update proposal parsing, Code Mode declarations, and revision context. Validate deliverables against the effective Project and reference set after existing replacement/inheritance rules. Deliver the saved structured contract alongside the revision and document IDs.
- [ ] Validate submit against the exact saved revision before consuming the turn's staging slot. Return a repairable structured result with `error`, `mode`, `step_id`, `deliverable_id`, `requires` and `action` where applicable. Keep existing Max Parallel readiness blockers for a missing, stale, or unsupported check. A valid graph with a Max readiness blocker keeps its valid Sequential and DAG choices. A graph error returns to the Leader for correction before it publishes.
- [ ] Recheck the immutable revision and selected submission under the existing publish and approval transaction boundaries. Test concurrent revision change, identical replay, changed coverage obtaining a new submission ID, approval of superseded submission being refused, and legacy rows surviving restart.

### C. Approved execution and UI regression coverage

**Owns** `apps/host/src/missions/build/{leader_graph,selection,sequential,freeze}.rs` when production changes are needed and existing orchestration fixtures/tests under `apps/client/src/domains/mission/`. Can write regression fixtures in parallel using the frozen contract and land end-to-end assertions after B2.

- [ ] Verify the approved mode and its saved mapping reach Build after restart. Check one fresh Builder for Sequential, exact approved Work Slice IDs for DAG, and checked Freeze evidence before Max Parallel Workers dispatch. Follow existing handoff and reference validators. Bind the handoff to the approved coverage through Host-derived step data. The model's handoff prose and named checks remain reviewable instructions.
- [ ] Assert no execution occurs on preview submission or mode selection. Verify the accepted mode uses approved agent IDs, dependencies and references, and the model cannot provide different values in the launch payload. Verify a malformed handoff returns a recoverable tool result.
- [ ] Check mode switching uses the corresponding saved graph, Verify stays visible, and a Max Parallel readiness blocker leaves eligible modes usable. Prefer existing UI components. Change client production code only if the regression demonstrates a display or blocker issue. The document selector keeps a clear primary spec and distinct attachments.

## Parallel execution and limits

1. The integration owner records the current diff and fixes the shared wire names before dispatch. Preserve pending recovery edits, especially the existing changes in Specify and the Client recovery tests. Workers use isolated T3 worktrees and receive relevant unpublished changes only where needed. Avoid broad repo copies or unrelated patches.
2. In wave one, dispatch A, B1 and C's test design in parallel. Use Pi Wireloop DeepSeek, `wireloop/deepseek-v4.1-flash-1214`. Cap workers at three. Each worker gets one owning scope, named test cases, and explicit stop conditions. Keep C to fixture work while B1 defines the contract.
3. Integrate B1, then dispatch B2. Integrate A independently. Continue C against B2 once the save/approval path is available. The integration owner resolves shared declaration, fixture and module edits and reviews the combined diff.
4. **MANDATORY.** Use Forge through the default Nix shell for Rust builds and tests. Only the integration owner compiles. At most two build jobs and two test jobs. Check for active builds before running another. Direct `cargo check`, `cargo build`, `cargo test` and `cargo nextest` are prohibited for this work. Workers report any specific blocker with paths, reproduction, and their diff.

## Verification sequence

- [ ] Run `nix develop -c forge test --fast --locked -p sakti-protocol --build-jobs 2 -j 2 orchestration` for focused protocol tests. Run the Runtime Contract prompt tests with `nix develop -c forge test --fast --locked -p sakti-runtime-contract --build-jobs 2 -j 2`.
- [ ] Run `nix develop -c test-host --test specify_service`. Check corrected submit, atomic state, stale approval, and frozen check blocker cases.
- [ ] Run `nix develop -c test-host --test builds_service` with the relevant execution filters, then `nix develop -c test-host --test leader_continuity` with the approved orchestration/restart filter. Run one command at a time.
- [ ] Run `nix develop -c fmt-check`. If Client code or tests changed, verify NSH 0.10.0 in the pinned shell, then run `nix develop -c nsh check apps/client` and `nix develop -c nsh test apps/client`.
- [ ] Treat the regression as closed when a previously failing dependency example is rejected with a repair instruction, a corrected three-mode submission saves, switching modes uses that submission, and selecting Max Parallel runs the approved check before dispatching its Workers. A real provider smoke is useful separately. The regression itself runs with local fixtures.

This document is the implementation plan. The current Mission and its saved revisions are outside the implementation scope.
