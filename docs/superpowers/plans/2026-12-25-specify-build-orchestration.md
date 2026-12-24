# Specify and Build Orchestration Implementation Plan

> **For implementation agents:** Use the repository TDD skill and the subagent-driven development or executing-plans skill. The integration owner coordinates the waves and runs the shared verification queue. Checkboxes track deliverables.

**Goal** — Let the user agree on a multi-document specification, compare three execution plans at approval, and follow the chosen plan through Build, repair, and Verify.

**Architecture** — Version specification content and references together. Store an immutable set of lightweight execution previews against that specification revision and authorize one mode with the user's approval. Reuse the existing Leader, Build scheduler, Worker sessions, and Verify pipeline. Launch details and runtime progress attach to the authorized plan, with an auditable repair history.

**Stack** — Rust Host, SQLite with Reylo migrations and generated SQLx queries, existing Sakti Code Mode bindings, NSH TSX Client, Forge in the pinned Nix shell.

## Scope and working baseline

- Use the accepted [interactive mockup](../../../.scratch/mission-build-and-review/specify-orchestration.prototype.html) as the local design reference while it is available. This plan records the interaction independently of that scratch file.
- The old branch supplies behavior references for the [three mode names](../../../../sakti-code-old/apps/desktop/src/domains/workspace/components/build-mode-split-button.tsx), [Sequential](../../../../sakti-code-old/packages/server/src/hub/chat-hub.ts), and [Contract Freeze](../../../../sakti-code-old/packages/server/src/mission/mission-prompts.ts). Port the behavior through current Host services.
- The current Specify Leader has separate Markdown and reference proposal slots, and the reference path wins if both are staged in one turn. Current Build planning already accepts `seq`, `dag`, and `max`, but `seq` serializes slice dependencies. Current Worker todos are advisory, keyed by attempt, and replace the full list. Verify already routes findings to a repair Leader and moves a passed candidate directly to Review.
- Before delegating implementation, capture the current prompt edits in the shared base or give each affected Worker the exact patch. Fold those edits into the new tool contract. Preserve unrelated workspace changes. Use only disposable Git repos and databases in tests.
- The three Pi Wireloop DeepSeek Workers are for implementing this plan. The product scheduler continues to honor existing slot and budget limits along with the user's selected Mission mode.

## End-to-end contract

| Step | Actor and operation | Durable result and UI |
| --- | --- | --- |
| 1. Draft spec | Specify Leader calls `specify.propose` as discussion settles. | One revision contains the main Specification and selected document snapshots. Show **Specification ready** with the file list. Leader asks whether the spec is correct or needs edits. |
| 2. Plan | User agrees to the spec. Leader checks `provider.list` and discusses division of work, dependencies, models, and Verify. | Keep planning in the Specify conversation. Explain tradeoffs and use exact provider/model IDs. |
| 3. Submit | Leader calls `specify.submit` with the spec revision and a lightweight plan for each mode. | Save a submission ID and its immutable preview. Show **Orchestration plan** and **Orchestration mode** as an inline chat item. Changing mode redraws immediately from stored data. |
| 4. Approve | User clicks **Approve & Start Build** for the selected mode. | Pin the spec revision, submission ID, selected mode, Project scope, and effective provider/model choices. Revalidate the reviewed documents. Commit approved repo files on the Mission branch when needed. |
| 5. Launch | Leader calls `orchestration.launch` after preparation. Max runs and commits Contract Freeze before launching Worker worktrees. | Attach detailed handoffs to the authorized nodes. Sequential launches one fresh Builder session. Parallel modes schedule Workers from the approved commit pins. |
| 6. Verify | Host starts a fresh independent Verify session after Build outputs integrate. | Bind evidence and verdict to the exact combined candidate and specification. Route all outcomes to Leader context. Open Review on pass, schedule a Leader turn on actionable findings, record interruption when there is no verdict. |
| 7. Repair | Leader resumes a relevant slice or adds in-scope repair slices and launches new Workers. | Show appended repair nodes and the triggering findings in Orchestration. Verify the new candidate after integration. Require renewed approval when scope or acceptance criteria change. |

### Tool semantics and wire models

Use the existing provider selection representation unless a shared protocol change requires otherwise. Examples below use TypeScript names to specify the wire shape. Persist canonical Host-resolved selections so visible labels and actual runtime choices agree.

```ts
type AgentConfiguration = { agent_id: string; model: string | null; options: Record<string, string> };
type Mode = "seq" | "dag" | "max";
type DependencyStep = { id: string; title: string; depends_on: string[] };
type Step =
  | { id: string; kind: "todo"; title: string }
  | (DependencyStep & { kind: "work_slice"; project_id: string; agent: AgentConfiguration })
  | (DependencyStep & { kind: "contract_freeze"; project_id: string; agent: AgentConfiguration; summary: string })
  | (DependencyStep & { kind: "verify"; agent: AgentConfiguration });
type Modes = {
  seq: { builder: AgentConfiguration; steps: Step[] };
  dag: { steps: Step[] };
  max: { steps: Step[] };
};
type TodoSeed = { id: string; text: string; required: boolean };
type SliceHandoff = {
  step_id: string;
  objective: string;
  reference_ids: string[];
  todos: TodoSeed[];
  acceptance_checks: string[];
  owned_paths?: string[];
};
```

- **`specify.propose`** takes typed specification content and optional reference selections. A content-only change inherits the last saved reference set. Explicit `references: []` clears the set. A reference-only change inherits the last saved specification. For compatibility, a first reference-only draft uses the approved Mission objective until the Leader supplies the technical Markdown. Reject an empty update and save both parts atomically when both change. Keep Project file, Git-pinned file, and inline Mission sources from the current reference contract. A staged tool receipt means the turn has yet to persist the revision. Report saved revision, attached sources, or the actual validation error after the turn.
- **`specify.submit({ revision, modes })`** records a reviewable plan set for that exact current revision. Each mode owns its steps, allowing a different split. Preview steps carry scope through the approved spec and Project IDs, plus titles, dependencies, resolved agents, and a compact Contract Freeze description where applicable. Full objectives, per-Worker references, and acceptance checks are filled for the selected mode only. Expose `specify.submit` once a spec revision exists. Replace the agent-facing `specify.propose_references` and `build.request_approval` entries in the same integrated cutover.
- **User approval input** extends the existing Build approval request with `submission_id` and `mode`, alongside its specification revision and previewed Project pins. One transaction consumes the submission, approves the specification, and reserves Build. Server-side compare-and-set rejects stale approval after a revision or submission changes, even if the Client still displays an old card. Repeat of the same request replays the same authorization. Persist the selected payload independently of future specifications and provider settings.
- **`orchestration.launch({ handoffs })`** attaches complete execution details to the current authorized selection, inferred from the Leader's grant. For Sequential, send exactly one handoff with reserved `step_id: "builder"` and seed its todos from the approved checklist. Reserve `builder` from user-defined Sequential step IDs. For parallel modes, match every `step_id` to a pending authorized Work Slice exactly once. Model, Project, slice ID, and dependency order come from authorization. Reuse the scoped execution grant for Verify repairs with the persisted finding and repair record. Return a structured error for missing/extra handoffs or invalid fields. Replaying an accepted launch returns its receipt without creating another session or worktree.
- **`worker.update_todos`** remains the checklist tool. Add durable item IDs and states `pending`, `in_progress`, `done`, `skipped`. A skip requires a reason and retains any supporting evidence. Seed the approved items before first dispatch. Preserve required items across replacements or use an atomic ID-based update, depending on the existing update path. Reject edits from fenced attempts and prevent deleting required items. Expose the same capability to the Sequential Builder. Status projection may fall back to the existing historic boolean checklist when reading an old attempt.
- **`worker.complete`** requires closed required items and reported acceptance-check results. Its receipt still goes through existing candidate and integration verification. Incomplete todo state permits manual Stop, failure, pause, or a question. It blocks only declaration of completion and downstream scheduling.

### Graph rules

- **Sequential** has ordered `todo` steps and one Verify. The Client renders **Builder → Verify**, with the todos in the Builder hover card. One fresh Build session does the checklist across the approved Project worktrees and records each Project's result for Verify. Use the same session for follow-ups and explicit resume. Verify gets its own fresh session.
- **Parallel DAG** uses Work Slice dependencies and a final Verify. The Host releases a dependent only after its prerequisite result is integrated.
- **Max Parallel** includes Contract Freeze, Work Slices, and final Verify. Freeze publishes checked shared interfaces or schemas in a dedicated Mission-branch commit based on the approved spec commit. Worker worktrees branch from that commit. Keep dependencies that require a real implementation. A cross-Project implementation freezes the relevant Project commits as one authorized set before releasing work.
- Validate modes and step kinds together, unique IDs, bounded field sizes, known Project IDs, valid references and model options, unknown edges, cycles, and one reachable Verify terminal. Verify must depend transitively on every Build leaf. Max must have a Contract Freeze step upstream of each Worker. Reuse the current limits of 64 Work Slices and 32 prerequisites per slice unless schema tests justify tighter limits. Terminal Verify waits for integration receipts, not only step labels.
- Show `agent` on each executable node. For a Sequential checklist, show the model once on Builder and separately on Verify. Pin a valid concrete choice on approval when a tool input asks for a provider default. If the pinned choice becomes unavailable, show a blocker and ask the user for the explicit new choice.
- A revised specification or changed initial execution plan invalidates unconsumed submissions. Material changes discovered before initial launch require a new plan approval. Once Build runs, repairs to satisfy approved acceptance criteria can add nodes or reuse existing ones without another approval. Scope expansion or acceptance-criteria changes go through Specify and approval again. Preserve the originally approved graph and append repair provenance to the runtime graph.

## Parallel schedule and file ownership

Use up to **three concurrent implementation Workers**, all Pi Wireloop DeepSeek, with disjoint write paths. The integration owner takes shared protocol, migrations, generation, and builds. If a lane's model is unavailable, report it and reduce concurrency. Use isolated worktrees for Workers and a canonical integration checkout for builds. Assign deliverables by patch ownership and keep worktree changes out of the main checkout until integrated.

| Wave | Integrator | Worker A | Worker B | Worker C |
| --- | --- | --- | --- | --- |
| 0 | Freeze protocol, fixture shape, database migration ownership, and verification queue. Capture current failures relevant to the change. | — | — | — |
| 1 | Publish shared wire fixtures, generated query work, and review patch boundaries. | Specify save and submit. Own `missions/specify` and `specify_service` plus coordinated prompt files. | Build approval, Commit Freeze, launch, and scheduling. Own `missions/build`, `missions/work_slices`, and `work_slice_host_e2e`. | Client approval, selector, graph, and hover cards. Own `apps/client/src/domains/mission` and Client fixtures. |
| 2 | Integrate Wave 1, then wire shared admission and run the targeted suites. | Todos and fresh Sequential Builder. Own Worker handoff, execution, todo binding, and Worker tests. | Verify outcome delivery and automatic in-scope repairs. Own `missions/verify`, repair-route code, and Verify tests. | Hydrated prompts, compact payload examples, Client/Host fixture conformance. Own runtime-contract prompt builders and tests once Worker A has handed off its prompt changes. |
| 3 | Integration, crash and replay tests, controlled smoke, and final checklist. | Patch fallout in owned paths if needed. | Patch fallout in owned paths if needed. | Patch fallout in owned paths if needed. |

Worker B designs against the Wave 0 contract while Worker A implements submit. Worker C can implement and test against the shared fixture before the Host projection is wired. In Wave 2, the integrator owns writes to `missions/specify/bindings.rs` that combine launch and Leader rework, and owns the integration tests that cross workers' boundaries. Keep schema and generated code updates in one patch stream to avoid migration conflicts. Land each task after focused verification.

## Tasks and regression tests

### 0. Freeze the contract and capture baseline

**Files** — [Protocol specification](../../../crates/protocol/src/specify.rs), [Build protocol](../../../crates/protocol/src/build.rs), [Host schema](../../../apps/host/reylo/schema.sql), [development guide](../../development.md).

- [ ] Pin field names and seed one shared CSV-export fixture with all three modes, explicit resolved agents, and distinct Project file and inline document references. Include rejected fixtures for a stale revision, invalid mode, cycle, disabled model, and Verify that misses a leaf.
- [ ] Map existing schema and receipts to the new plan. Keep existing approved builds recoverable under their stored representation. Use a versioned decoder or transitional internal read path. Retire obsolete agent-facing tools in the new path without deleting historical receipts or clearing the user's database.
- [ ] Add named tests as specified below before changing behavior. For baseline, run only the targeted tests or direct existing regression that the task touches. Record binary, filter, elapsed time, and any existing failures.

### 1. Save one specification revision and submit multiple mode previews

**Files** — [Specify bindings](../../../apps/host/src/missions/specify/bindings.rs), [dispatch](../../../apps/host/src/missions/specify/dispatch.rs), [references](../../../apps/host/src/missions/specify/references.rs), [store](../../../apps/host/src/missions/specify/store.rs), [HTTP](../../../apps/host/src/missions/specify/http.rs), [tests](../../../apps/host/tests/specify_service.rs).

- [ ] Test one proposal containing new Markdown and two attachments, then assert one new revision, both saved documents, and distinct repo and inline source metadata. Invalid second attachment must leave prior content, references, and submission unchanged. Add tests for content-only, reference-only, explicit clear, stale base, and stopped turn.
- [ ] Replace competing proposal slots with one typed draft staging path. Capture references outside the write transaction using existing pinning. Compare-and-set against the expected revision while saving content and reference metadata in one transaction. Persist and publish the authoritative save outcome.
- [ ] Test all three preview modes storing against revision 3, repeated submit, superseded submit, model lookup failure, and new revision invalidating an unapproved submission. Preserve the prior authorized snapshot when new drafts arrive later.
- [ ] Add `specify.submit` with typed mode validation and current spec pin. Record one immutable plan set per accepted submit. Return validation errors actionable by Leader. Serve the saved projection through existing Specify/Build response and activity paths.

### 2. Approve, prepare commits, and launch only the selected plan

**Files** — [Build approval](../../../apps/host/src/missions/build/approval.rs), [prepare](../../../apps/host/src/missions/build/prepare.rs), [launch reservation](../../../apps/host/src/missions/build/leader_graph.rs), [graph](../../../apps/host/src/missions/work_slices/graph.rs), [tests](../../../apps/host/tests/work_slice_host_e2e.rs).

- [ ] Test approval in two Client windows with different submission IDs, repeated request IDs, and an attempted approval after an attached spec file changes. Assert no graph or Worker admission for stale/changed inputs. Test unrelated dirty and staged files, already-committed spec files, and inline-only specs.
- [ ] Pin approved content and Git source identity. Stage and commit only approved repo paths on the Mission branch. Verify content digests again at the side-effect boundary. Reuse a current matching commit, skip empty commits, and persist per-Project receipts to resume safely after a partial multi-Project operation. Keep the current Build preparation error recovery behavior. A branch or file race surfaces a specific blocker.
- [ ] Test launch payloads with a missing slice, a second Worker/model, an added edge, a duplicate handoff, and a launch replay across restart. Implement authorization-backed validation and an idempotent reservation. The selected plan is the only executable input even if the Client sent multiple previews on submit.
- [ ] Test DAG dependency release using successful integration and a failed integration receipt. For Max, test checked contract commits before any Worker worktree is created, same commit pins for concurrent Workers, failed freeze checks preventing dispatch, and a real implementation dependency remaining blocked. Do not include a whole-worktree `git add -A` in commit preparation.
- [ ] Keep explicit initial reapproval for material graph/model changes. Freeze can surface overlapping ownership, changed review inputs, or a rejected contract; no automatic silent rewrite of the approved preview.

### 3. Render the approval card and selected graph in shared chat

**Files** — [Specify panel](../../../apps/client/src/domains/mission/specify/SpecifyPanel.tsx), [document list](../../../apps/client/src/domains/mission/specify/SpecificationDocuments.tsx), [Specify wire parser](../../../apps/client/src/domains/mission/specify/wire.ts), [Work Slice graph](../../../apps/client/src/domains/mission/work-slices/WorkSliceGraph.tsx), [Client tests](../../../apps/client/src/domains/mission/specify/__tests__/Specify.test.tsx).

- [ ] Add a fixture with the spec saved and no plan, followed by an orchestration submission. Confirm file rows remain accessible and the approval item appears at the submitting turn, including after navigating away and reopening.
- [ ] Render **Orchestration plan**, **Orchestration mode**, and **Approve & Start Build** using shared card, selector, and Host snapshot paths. Mode change is local, updates the visible plan immediately, and approval sends exactly the displayed submission ID and selected mode. Preserve the user's current mode across live updates to the same submission. Drop it when switching generations if the saved selection is invalid.
- [ ] Extend `WorkSliceGraph` to project nodes from `steps` and draw edges from `depends_on`. Sequential shows only Builder and Verify nodes. DAG tests assert blocked prerequisites. Max tests assert fan-out from Contract Freeze and both incoming edges at the join. Show Model and Provider labels with the existing runtime icons where supported.
- [ ] Use the shared NSH hover card for descriptions, checklist, dependencies, and repair origin. Verify the card at desktop and narrow widths with mouse, keyboard, and tap. Show approval state, pending operation, paused/failed distinction, launched state, and a changed-document message without duplicating a sticky panel.

### 4. Start fresh Builder/Worker sessions with durable todo state

**Files** — [Worker dispatch](../../../apps/host/src/workers/execution/dispatch.rs), [handoff](../../../apps/host/src/workers/execution/handoff.rs), [Worker bindings](../../../apps/host/src/workers/codemode.rs), [Worker chat tests](../../../apps/host/tests/worker_chat_execution.rs), [recovery tests](../../../apps/host/tests/worker_recovery_service.rs).

- [ ] Test Sequential with the same provider and model as Specify and with different settings. It must open exactly one fresh Build session, receive the scoped approved handoff, reuse that Build session for all checklist items and follow-ups, and expose the shared composer controls. Start Verify in its own fresh session.
- [ ] Persist Worker and Builder checklist seeds before dispatch. Attach todos to stable slice IDs or the Sequential Builder node, with attempt provenance for results. Preserve progress on resume or replacement even if upstream errors. Worker replacement reconciles evidence against current worktree state. Record superseded attempt evidence and fence it from writing new state.
- [ ] Test required pending, valid skipped with reason, invalid skipped, add optional follow-up item, and an attempt to erase or replace a required todo. Reject completion while required items are unresolved, but permit Stop. Test user stop → Paused, provider error → error, dependent remains blocked, and explicit resumption according to existing recovery controls.
- [ ] Publish current checklist/model/status through existing activity and snapshot paths. Reuse the same todo tool and data for Builder and Workers. Keep acceptance checks and sealed integration independent of todo completion.

### 5. Route Verify verdicts and implement in-scope repair

**Files** — [Verify store](../../../apps/host/src/missions/verify/store.rs), [review dispatch](../../../apps/host/src/missions/verify/review.rs), [Leader rework port](../../../apps/host/src/missions/specify/rework_port.rs), [repair integration](../../../apps/host/src/missions/work_slices/adjustment.rs), [Verify chat regressions](../../../apps/host/src/missions/verify/tests/chat.rs).

- [ ] Test three outcomes against an exact candidate. Pass records a verdict, makes the summary and commit available in Leader context, and opens Review without an automatic redundant Leader turn. Findings enqueue one actionable Leader turn with evidence and affected scope. Interruption records retryable state without manufacturing a verdict or launching repair.
- [ ] Test Leader routing a finding to an existing slice, adding a repair slice with a new Worker in the same approved scope, and asking for missing evidence without modifying a worktree. Append repair records with finding IDs and parent candidate pins. Validate Project and approved acceptance scope and keep existing no-progress and repair-budget rules visible.
- [ ] Assert in-scope repair launches without a new Build approval. Scope or acceptance-criteria changes hold the repair for Specify and approval. Preserve the authorized initial plan and distinguish the new repair node in the runtime projection.
- [ ] Integrate repairs before re-verifying a new candidate. Test late verdicts from older candidates, duplicate findings, partial repair integration, and restart between repair job reservation and dispatch. An old pass must never open Review for a changed commit.

### 6. Cut over tools, prompts, and end-to-end coverage

**Files** — [Specify prompt](../../../crates/runtime-contract/prompts/roles/specify.md), [Build graph prompt](../../../crates/runtime-contract/prompts/roles/build-graph.md), [Worker prompt](../../../crates/runtime-contract/prompts/roles/worker.md), [Verify prompt](../../../crates/runtime-contract/prompts/roles/verify.md), [prompt builder tests](../../../crates/runtime-contract/tests/prompt_builders.rs), [Unified Leader tests](../../../apps/host/tests/unified_mission_leader.rs).

- [ ] Teach the exact sequence in the hydrated Specify prompt. Propose documents, ask user to review, discuss work division, check `provider.list`, then submit all lightweight previews. Show usage through `sakti_codemode` and discovery via `api()`. Mark todo tool completion limits and what constitutes a confirmed Host save.
- [ ] Teach Build launch to work from a pinned submission, fill only the selected mode, pass detailed handoffs and todos, and handle structured errors without ending the turn. Teach Contract Freeze vs implementation dependencies and send Verify outcomes into Leader context. Teach Verify to report insufficient evidence separately from confirmed discrepancies.
- [ ] Regenerate hydrated fixtures. Assert retired names are absent from live descriptions and prompts, and that Build launch is unavailable to an unapproved Specify call. Preserve stored historical receipts as readable evidence.
- [ ] Run deterministic end-to-end flows for all three modes across real Host entry points with fixture adapters. Assert file attachment rows, selection/approval, exact Worker models, commit pins, todo persistence, distinct Verify outcomes, allowed repair append, and Review for the final candidate. Use a real local Git fixture for snapshot and commit transitions and no paid provider calls for regressions.

## CPU and test budget

- Allow up to three model workers for editing or independent investigation. The integration owner alone starts heavy builds and tests. Workers hand back a patch and named test targets, or use the shared queue. Avoid simultaneous Forge, Cargo, Clippy, NSH native build, and smoke verification.
- Reuse the pinned Nix environment and existing writable Forge artifact store. Keep separate target directories per worktree and run expensive builds on the canonical checkout so unchanged commands reuse artifacts. Use the same flags/profile across runs. Avoid cache cleans and new target directories during normal iteration.
- Start with **two compiler jobs and two test processes**. Use low-priority execution where available. If the desktop becomes sluggish, stop launching checks and reduce the active lane to **one compiler job and one test process** at the next safe invocation. Check for an active compile or target lock before a retry. Do not run a second command behind an existing lock.
- Verify one or two named regressions before growing scope. Forge's fast runner distinguishes `--build-jobs` from `-j`. Build the helper once in the integration checkout and use its path for Host integration tests. Run full-package or workspace checks once after integration, in the same queue, rather than at every patch. Document any tests delegated to CI and report their result separately. Schedule native NSH tests when Rust verification is idle because the native extension may compile through a separate runner.
- Compare Forge artifact hits/misses and time spent compiling versus running tests when a run unexpectedly rebuilds. Consult [development guide](../../development.md#build-and-test) before changing toolchains or cache paths. Publish command, elapsed time, and exact failing cases once per check. Preserve actual exit status and avoid terminating active build sessions just to retry.

Focused commands from the repo root:

```sh
nix develop -c forge fmt --all -- --check
nix develop -c forge test --fast --locked -p sakti-host --test specify_service --build-jobs 2 -j 2
nix develop -c forge test --fast --locked -p sakti-runtime-contract --test prompt_builders --build-jobs 2 -j 2
nix develop -c forge build --locked -p sakti-codemode-helper -j 2
SAKTI_CODEMODE_HELPER_BIN="$PWD/target/debug/sakti-codemode-helper" \
  nix develop -c forge test --fast --locked -p sakti-host --test work_slice_host_e2e --build-jobs 2 -j 2
nix develop -c nsh --version
nix develop -c nsh check apps/client
nix develop -c env CARGO_BUILD_JOBS=2 nice -n 10 nsh test apps/client -j 2
```

For Host changes, also run focused `unified_mission_leader`, `worker_chat_execution`, `worker_recovery_service`, and `verify_workspace_continuity` with the same Forge caps. Start with the new case filter where the target includes shared fixtures. For the final integrated strict Clippy run, use the pinned Cargo shell and `-j 2`. Generate and check Host queries with `scripts/host-queries.sh --write` and `--check` in separate serial runs as needed. Run `scripts/smoke-host.sh` only after building the Host once, with the binary path from the [development guide](../../development.md#build-and-test).

## Release acceptance

- [ ] User can review all saved app and repo spec documents before orchestration appears.
- [ ] One selector changes all three previews without an agent call. Visible step models and selected dependency graph match the approved payload.
- [ ] Stale plan approval, relaunch replay, provider change, Git race, and Host restart cannot start unauthorized or duplicate work.
- [ ] Sequential has one fresh Build session, correct Builder and Verify labels, and the agreed hover checklist. Parallel modes honor integrated dependencies and Contract Freeze order.
- [ ] Worker pause or replacement preserves todo progress. Completion needs required items and acceptance evidence. Legitimate skips, errors and manual Stop remain usable.
- [ ] Leader receives Verify context, repairs within scope without extra approval, and Verify passes only the current combined candidate before Review.
- [ ] Targeted regressions, prompt fixtures, real native preview, and final smoke results are recorded with resource settings and any coverage deferred to CI.

## Integration checkpoint

- The shared protocol validates all three preview modes and checks that launch handoffs target only approved steps and references. The first five targeted protocol cases and three prompt builder cases passed with two compile jobs and two test processes.
- The first Specify suite run passed 38 tests before the two delivery-context regressions failed. Both regressions passed on a focused rerun after making optional historical candidate data tolerant of old fixtures.
- NSH 0.10.0 check passed after the approval wiring. The full Client test suite passed 187/187 with two test processes, including the inline plan, local mode changes, exact approval, and approved selection after remount.
- Build approval owns the orchestration selection transaction. The targeted Host end-to-end cases passed for superseded submissions on the same revision, exact replay, persisted approved mode, and files that changed after review. The production Code Mode regressions also passed for submit cancellation, a concurrent specification edit, and preserving the exact authorization across restart.
- Sequential can span multiple Projects with one Builder attempt. All new Sequential work runs directly in the approved Mission worktrees. The first Project only supplies the attempt's ledger identity. Code Mode exposes a Project selector for file tools and explicit Bash working-directory choices when several mounts are present. The Host records the primary commit without merging a child branch, and Verify also requires the companion commit results. Existing Sequential attempts retain their recorded worktree when resumed.
- The approved DAG Host end-to-end regression verified that the prerequisite receives its own Worker attempt while the dependent still has no reservation.
- Max Parallel requires an approved verification script, verifies the exact candidate before updating the Mission branch, and gates Worker worktree creation on the checked commit. The real Code Mode and Bubblewrap regression passed for blocking early launch, leaving the branch untouched when the script fails, publishing the checked commit, and replaying that receipt. A full scenario through Worker execution and Verify remains open.
- Verify can hold a candidate for missing evidence and append new repair work within scope without another approval. The focused regressions passed for preserving the candidate and budget while awaiting evidence and starting an in-scope repair after the user supplies it without resetting the budget. Retry currently resumes the Leader's evidence assessment. Reopening a previously integrated Worker session remains open. The existing integrated result stays immutable until a new repair result is accepted.
