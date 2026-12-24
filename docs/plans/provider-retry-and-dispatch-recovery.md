# Provider retries and safe dispatch recovery

## Outcome

A temporary provider failure should keep the current turn alive when the harness can retry the failed model request. A temporary Host startup failure should retry the same authorized turn when Sakti can prove the prompt never reached the runtime. Both cases should report progress in the existing conversation. If recovery is exhausted or unsafe, preserve the visible history and show the actual failure.

This applies to Captain, Project Onboarding, the Leader across Specify, Build, In Review, and Done, Workers, Verify, subagents including Explore, and assessments. A provider or role without a verified retry path falls back to its existing failure and explicit recovery behavior.

The motivating case is an Explore run through Pi and ClaudePeak. Explore recovered from a misspelled tool call, ran another search, then received a bare `524` at the next model response. Sakti had disabled Pi auto-retry and classified the status as a protocol fault. The already-executed search makes starting Explore over a different operation from retrying the model request.

## Implementation evidence

- The installed Pi 1.11.0 recovered from a bare `524` in a local HTTP probe. The model retried with the tool result in its input, and the tool executed once. Pi reported the failed response, retry start, successful response, retry end, and final settlement in that order.
- Vibe 3.2.1 defines ACP `_session/retrying` with a session identifier, category, and detail. Sakti can display native progress for that session. The notification carries neither a budget nor a delay.
- Live Host retries cover process-slot saturation and transient spawn failures for which the provider never started. The retry journal records separate launch reservations under the role's original authorized attempt. Role-specific restart recovery still determines whether it can admit a continuation. Carrying a parked launch reservation into a role's approved successor remains a separate integration step.

## What to borrow from T3 Code

Reference checkout `/tmp/t3code` at `2c3ffc10d`. Use these implementations and their tests as behavioral references, translated to Sakti's Rust, SQLite, and Reylo stack.

| Reference | Adaptation for Sakti |
| --- | --- |
| [EffectOutbox claim](/tmp/t3code/apps/server/src/orchestration-v2/EffectOutbox.ts:805) and [retry](/tmp/t3code/apps/server/src/orchestration-v2/EffectOutbox.ts:936) | Atomically claim due work, persist the next eligible time, and condition settlement on the claim owner. Reuse existing attempt journals as the source of dispatch evidence. |
| [EffectWorker retry policy](/tmp/t3code/apps/server/src/orchestration-v2/EffectWorker.ts:1054) and [ordering regression](/tmp/t3code/apps/server/src/orchestration-v2/EffectOutbox.test.ts:450) | Use a bounded retry policy with cancellation and per-conversation ordering. Preserve capacity for unrelated runs during backoff. |
| [Missing native session recovery](/tmp/t3code/apps/server/src/orchestration-v2/ProviderTurnStartService.ts:3439) | Consider replacement only after proof that no prompt was offered and only where Sakti already supports authorized context reseeding. |
| [Pi retry events](/tmp/t3code/packages/provider-pi/src/server/adapter.ts:2718) and [stream recovery tests](/tmp/t3code/packages/provider-pi/src/server/adapter.test.ts:3546) | Observe the harness retry lifecycle, keep the turn open, and clear provisional failures when the harness recovers. |
| [Codex retry notifications](/tmp/t3code/apps/server/src/orchestration-v2/Adapters/CodexAdapter.ts:6314) | Reflect Codex's native progress and use the actual terminal outcome. Preserve an unknown retry count when Codex supplies none. |

Sakti starts from [dispatch evidence](../../crates/runtime-contract/src/lib.rs#L67), [provider routing](../../apps/host/src/harnesses/mod.rs#L271), and [explicit workspace recovery](../architecture/protocol.md#explicit-workspace-recovery-v1). Keep Sakti's existing authority and checkpoint rules. Preserve the explicit **Resume All** boundary after Host restart.

## Retry policy

| Boundary | Owner | Action |
| --- | --- | --- |
| Transient launch or transport failure, with positive proof of no offer or tool access | Sakti Host | Retry the same logical request after **3s, 6s, and 9s**. The budget is three retries after the original attempt. Use a fresh physical attempt and recheck authority before each offer. |
| Temporary upstream model failure within a live, retry-capable session | Harness | Allow its native retry to continue in that session. Report its actual timing and budget when known. Use a single retry owner for the model request. |
| Prompt may have been offered, runtime identity is unknown, or tool effects cannot be ruled out | Existing recovery workflow | Preserve the transcript, receipts, and failure. Offer only the continuation already supported by the role's recovery rules. |
| Authentication, inactive subscription, unsupported configuration, policy denial, invalid model, cancellation, superseded work, or semantic rejection | Current turn owner | Settle promptly with an actionable outcome. |

Classify retryable launch faults from adapter evidence. A generic `Protocol`, numeric HTTP status, or timeout alone does not prove safe dispatch. Normalize a proven upstream `524` to a provider timeout while retaining the sanitized native status. An authoritative rate-limit delay belongs to the layer managing that request. Initial support for Vibe depends on what its pinned ACP runtime can prove and report.

## Design and implementation phases

### 0. Pin the contracts and capture the failure

- Inventory the live and explicit recovery entry points for every role and provider. Record where a physical attempt is created, execution authority becomes available, prompt dispatch becomes ambiguous, and terminal state is committed.
- Exercise the installed Pi binary with a local scripted HTTP peer. Return a bare or structured `524` after a completed tool result, capture the actual RPC event order, and count upstream requests and tool executions. Verify the harness recognizes the configured transient errors and that hard errors fail immediately. Use this evidence before enabling native retry on any Pi version.
- Confirm the test seams below before writing tests. Freeze the retry policy and the restart boundary in a small decision record if implementation exposes a material contract change.

### 1. Introduce a bounded Host retry through one real route

- Start with Captain through its normal turn endpoint and a scripted provider. Make its first typed pre-dispatch fault fail the test, then implement the minimum needed for the same logical turn to complete after one retry.
- The role keeps ownership of the logical turn and its existing journal. Put shared retry policy and scheduling at the Host dispatch boundary, with role-specific hooks for reservations and revalidation. Keep each launch as a single adapter attempt. Give each physical attempt its own dispatch evidence, trace, and scoped grant.
- Verify cleanup of the previous process and grant before a successor can offer the prompt. Retry from the approved checkpoint or original authorized input. Revalidate the saved selection, provider/account, worktree or candidate, scope, permissions, revision, and current reservation wherever the role already requires them. Preserve the stored user exchange and avoid duplicate tool or approval entries.
- Break the wait immediately on Stop, shutdown, or supersession. Release process slots while waiting and retain the logical conversation reservation. Apply the shared policy only when a role can enforce the same fence.

### 2. Persist eligibility and extend across phases

- Reuse domain attempt journals for terminal outcomes and the existing startup recovery transaction. Where they cannot express a pending dispatch retry, add a narrow Reylo-backed queue keyed by the logical operation and its authoritative attempt. Store the next eligible time, attempt count, claim owner, and a sanitized last failure. Keep prompts, grants, and credentials in their existing stores.
- Schedule and settle with transactional conditional updates. Use a single claim owner and reject stale owners or callbacks. Preserve per-conversation order without blocking unrelated conversations. Bound launch concurrency and avoid holding a transaction during a timer, subprocess operation, or network call.
- During Host shutdown or restart, park uncompleted retry work behind **Resume All**. A persisted waiting row or expired lease grants no dispatch authority. An approved continuation must re-prove the boundary and preserve the same logical operation's retry budget. A stale callback or duplicated recovery request must yield at most one successor.
- Wire Onboarding, Leader, Worker, Verify, subagent, and assessment adapters one role at a time. Follow the same path for Explore. Preserve existing Verify candidate checks, Worker delivery/reap checks, Onboarding draft checks, and subagent parent/assignment checks. Roll out only after each role proves a safe retry and a blocked ambiguous replay.

### 3. Make native retry observable in the same turn

- Implement Pi first by adapting T3 Code's retry event handling to Sakti's RPC reader. On a recoverable error, wait for the verified native retry lifecycle and terminal event. Keep tool receipts and committed output. Handle an exhausted retry, a retry followed by streaming, repeated events, abort, and a provider process disappearing during the wait. Enable native retry only when the pinned runtime passes the recorded protocol cases.
- Adapt Codex's existing `willRetry` handling to the same progress event. Probe Vibe and adopt only a verified native equivalent. Keep the selected provider and model stable unless an independent, explicitly authorized model-switch policy applies.
- Emit progress into the shared chat timeline with retry owner, current attempt, known limit and delay, and sanitized cause. Keep Stop available during both waits. The final error should replace retry progress on exhaustion, and a successful outcome should clear it. Log the logical turn, physical attempt, scope, runtime, model, retry decision, and cause so a repeated `524` can be diagnosed from Host logs and the Context Inspector.

### 4. Verify before rollout

- Review races and state transitions before any migration goes into use. Use a forward Reylo migration if new state is needed and test opening an existing database.
- Run focused Forge suites in the pinned Nix shell using two build jobs and serial test execution. Add the affected Client checks if chat events change. Run the provider matrix with local scripted peers, then do a live smoke test where credentials are already available. Record precisely which provider builds were exercised.
- Ship Host and native retry independently if necessary. A failed native capability check leaves its adapter on the existing terminal path.

## TDD seams and acceptance cases

Use one red → green slice at a time. Drive behavior from an existing HTTP or WebSocket route against a real temporary Host database. Replace only the provider transport with a scripted peer, use a controllable clock for backoff, and assert prompts and tool deliveries at the peer. For retry classification, exercise recorded provider frames through the adapter. For the UI, drive the shared chat renderer with the same events.

| Slice | Regression and acceptance check |
| --- | --- |
| Host recovery | Fail startup once before offer, advance 3s, then finish. The peer sees one accepted prompt, the user sees one exchange, and retry progress precedes completion. |
| Budget and classification | Three repeated safe faults schedule 3s, 6s, and 9s, then settle after the fourth physical attempt. Hard failures settle immediately. A late reply after an ambiguous write creates zero successor prompts. |
| Concurrent work | Two claimants and duplicate callbacks cannot launch or settle the same attempt. A later turn in that conversation cannot overtake the wait. Another authorized conversation can proceed. |
| Cancellation and restart | Stop before the timer, race Stop with claim, kill the Host before and after the offer fence, and send duplicate Resume All requests. Check that restart itself sends zero prompts and only an eligible explicitly approved continuation can launch. |
| Role isolation | A changed user selection, account, permissions, mounted checkout, draft, Worker assignment, Verify candidate, or subagent parent blocks the corresponding retry. Parameterize across all applicable scopes and check that a stale attempt cannot publish. |
| Pi native retry | Run a tool once, return `524` from the next model request, and then succeed. The following request contains the existing tool result; the Host sends no second prompt, the tool runs once, and the same turn completes. Also cover exhausted retries, user Stop, and a status the harness declines to retry. |
| Codex and Vibe | Codex `willRetry` followed by success keeps the turn open. A terminal provider error settles once. A Vibe runtime with no verified support returns the original failure instead of resending the prompt. |
| Chat and diagnostics | Progress survives a Client reconnect, Stop works during backoff, and success or terminal failure settles the right turn. Retry events and logs expose status and correlation IDs without leaking credentials, raw headers, or full request payloads. |
