# Codex Leader recovery after Host restart

## Outcome

A Mission Leader can keep working after a restart through either **Resume All** or **Dismiss → send a new message**, including a simple “continue”. Each action creates at most one logical continuation, preserves the Mission's progress, and keeps the original execution policy. A rejected native checkpoint can lead to a fresh Codex session. A runtime that is still starting keeps the authorized turn queued and uses the existing bounded startup retry.

The production journal showed two first messages after restart failing with `policy_unsupported`, `not_dispatched`, and no raw runtime events. Both attempted an existing checkpoint. A message sent between the failures completed without using the prior checkpoint. This identifies the branch to investigate, but does not establish which checkpoint predicate failed. The separate Resume All path currently rejects any Leader provider other than Pi in `candidate`, before its existing Pi proof checks. Dismiss currently hides the Client notice locally.

## Behavior contract

| Entry point | Condition | Result |
| --- | --- | --- |
| New message after reopen or Dismiss | Checkpoint passes | Continue the native session normally. |
| New message after reopen or Dismiss | Checkpoint validation rejects the saved session before the new prompt is offered | Rebuild context from Host-owned Mission state. Send only the new message once in a fresh session. Keep the old turn and its recorded status. |
| Resume All | Native continuation has a valid, current authorization and checkpoint | Reuse that continuation where supported. |
| Resume All | Prior prompt positively proven unoffered and effect-free, but native checkpoint is absent or rejected | Admit one fresh successor and offer the original user input once. |
| Resume All | Prior prompt may have reached the model | Admit a fresh successor with a Host-authored continuation request and durable progress. Treat the previous user input as historical objective, not a fresh action. Recover completed tool receipts and reconcile unsettled effects. |
| Either | Runtime temporarily unavailable before offer | Keep the accepted intent with existing bounded startup retry and cancellation. Exhaustion is visible and retryable. |
| Either | Earlier effect uncertain | Inspect current state through granted reads. Permit unrelated work. Block retries and any dependent mutation until the affected receipt or checkout boundary is reconciled. Show the concrete operation being checked. |

### Shared rules

- Use typed restore outcomes. Separate saved-checkpoint compatibility failure from containment, hard policy, authentication, provider initialization, and filesystem failure. Only the checkpoint-specific outcome can replace a session. Do not classify generic `policy_unsupported` as transient or enable a weaker tool route.
- A Dismiss action writes no recovery state. A later user message gets normal current authority. If it wins before Resume All claims the same Mission, the old offer becomes stale. If Resume All has already claimed it, use normal active-turn admission and steer or queue behavior. Keep another Mission independent.
- Decide Resume All strategy from durable dispatch/effect evidence, not absence of transcript text. Summary, partial assistant output, and old tool calls provide context and never grant a new action. Use the current Host grants and present full authority again at dispatch.
- Keep the prior turn, new execution attempt and human request identities distinct using the existing successor/request receipts. Atomically claim at most one successor. Recompute phase, revision, provider/model, worktree identity and outstanding approvals at claim and before offer. Preserve authority fencing even if the earlier commit or tool ran without a text reply.
- Resolve stale approval UI as history according to existing policy and leave unresolved effect decisions visible. Never auto-approve, re-issue a pending tool, replay a possibly offered prompt, or infer that earlier writes are safe to re-execute. A fresh recovery context must include relevant completed tool outputs and unresolved actions. If existing mutation boundaries cannot enforce the affected scope, allow read-only reconciliation through existing grants until the fence can be cleared.
- Preserve the active turn's selection and its configured runtime. Carry forward the objective, current phase, pins, saved references, completed receipts and persisted partial progress within existing context caps. Do not silently discard unresolved operations during context assembly. Diagnostics log typed stage/reason and operation ID, never prompt contents, credentials or checkpoint bytes.

## Parallel handoff

Dispatch directly in T3 Code as Pi with the requested DeepSeek model. Confirm the exact enabled model ID in the Pi catalog at dispatch. Use fresh contexts, no more than three workers, and no substitute provider. Send each worker only its brief, the behavior table, and the shared interface sketch. Parent owns fault reproduction, public contracts, and integration. No dispatch during planning.

Parent prework: extend the fake Codex peer to distinguish resume and fresh start and reproduce the initial no-offer rejection. Pin the interface between adapter and Leader before dispatch. The adapter emits a checkpoint-specific pre-offer outcome or records same-turn replacement when it owns both inputs. The Leader owns the recovery intent (new input, provably unoffered retry, or continuation from durable progress). Both must expose enough evidence to verify exactly one prompt offer. Parent owns any shared edits under `crates/runtime-contract/`, `contracts/`, and shared persistence/coordination modules.

### A. Codex adapter and first chat

- Own [Codex startup](../../apps/host/src/harnesses/providers/codex/mod.rs), [checkpoint restore](../../apps/host/src/harnesses/providers/codex/plan.rs), and `apps/host/tests/codemode_codex_continuity{.rs,_fixtures/}`. Parent owns the shared harness dispatch file.
- Classify the exact rejection inside the checkpoint boundary. Ensure no resumed process or partially restored home leaks into a replacement; reuse native replacement input with the current policy and launch constraints. Report the stage and offer boundary.
- Acceptance: rejected checkpoint → one fresh prompt offer; valid checkpoint → native resume; hard policy rejection and failures after offer → no automatic resend. Report any other predicate requiring parent integration. No workspace recovery or Client edits.

### B. Leader Resume All

- Own [Leader recovery](../../apps/host/src/missions/specify/leader_recovery.rs), [Leader dispatch](../../apps/host/src/missions/specify/dispatch.rs) where recovery intent is passed, and `apps/host/tests/leader_continuity{.rs,_fixtures/}`. Parent owns other Specify files and common recovery HTTP/journal changes.
- Add Codex candidate admission alongside the existing Pi proof path. Inspect the current successor proof, claim and settlement before editing. Derive fresh recovery intent from durable evidence and revalidate it at dispatch. Preserve target ownership, original runtime selection, single-active-turn rules and request replay.
- Acceptance: valid continuation, rejected checkpoint with proven no offer, and prior offer with a saved effect each take their intended path. Duplicate Resume All and concurrent new chat never create competing successors. The prior-offer case cannot replay the old prompt or repeat the recorded effect. No Codex adapter or Client edits.

### C. Dismiss, chat and status UI

- Own [WorkspaceRecoveryNotice](../../apps/client/src/domains/workspace/WorkspaceRecoveryNotice.tsx), its recovery model and [WorkspaceRecovery tests](../../apps/client/src/domains/workspace/__tests__/WorkspaceRecovery.test.tsx), plus the Mission Specify UI only where it consumes recovery and queue state.
- Preserve local-only Dismiss and the normal composer path. Show a single queued/starting message while Host establishes the session. Report recovery receipt separately from the continuing chat, including the concrete reason when reconciliation is needed. Use existing components and wire fields unless parent approves a necessary addition.
- Acceptance: Dismiss → send “continue” produces one chat request and no recovery request. Reload/reattach retains the turn and partial history. Resume All double-click produces one recovery request. No Host or shared wire edits.

### Worker limits

- **MANDATORY. Use Forge in the default Nix shell for Rust builds and tests.** Direct `cargo check`, `cargo build`, `cargo test`, and `cargo nextest` are prohibited, including wrappers and direct paths. Use only the repo's documented Cargo shell for Clippy when needed.
- Parent alone runs compilers and test suites, sequentially. At most two build jobs and two test jobs. Workers can edit, add scoped regressions, and run `git diff --check`. No full workspace build, nested delegation, production DB writes, commits, or pushes.
- Give the first edit checkpoint within five minutes. Report the exact blocking file, symbol, and interface by ten minutes if unable to advance. Parent takes over or narrows the task if there is no reviewable patch at fifteen minutes. No general workflow audit.

## Integration and verification

1. Run the narrow red tests for each public seam. Start with `nix develop -c test-host --test codemode_codex_continuity <filter>` and `nix develop -c test-host --test leader_continuity <filter>`. Reuse their existing fixtures and process counters.
2. Run `nix develop -c test-host --test workspace_recovery_mixed` to check receipt replay and that other recovery scopes still behave. Use the same two-job wrapper for any extra targeted test. Run `nix develop -c fmt-check` and `git diff --check`.
3. In the pinned shell verify NSH 0.10.0, then run `nix develop -c nsh check apps/client` and the scoped NSH tests for WorkspaceRecovery and Specify. Limit any generated native compilation to two jobs.
4. Verify restart with an isolated fixture: one run clicks Resume All and the other dismisses then sends “continue”. Assert one offer and a useful reply per path, preserved history, no duplicate tool effect, cancellation while queued, actionable permanent failure, and isolation across Missions. Include the stale offer race. Report targeted test counts and whether a native UI run was exercised.

Scope is the Codex Mission Leader paths that share this dispatcher. Other providers and recovery scopes get compatibility checks. Broader provider rollout, control redesign and changes to the user's live Mission are outside this implementation.
