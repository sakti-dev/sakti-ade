# Worker model switching and runtime handoff

Let users stop a Worker, change its model, and continue the same Work Slice from the same chat. Keep the worktree, partial reply, and transcript available. Record which runtime and model the Worker moves from and to.

## User flow

1. Open the shared model picker in the Worker composer. Show the effective runtime and model for the current turn. List models the Host can run for this Worker.
2. While a turn is running, choosing a different model stages it for the next turn. Show a muted line above the composer, such as **Model switch pending** · Pi / GLM 5.3 Flash → Pi / GPT-6 Luna. For a runtime change, use **Context handoff pending**. The user can change or clear the choice before sending. If a runtime requires the current turn to stop first, explain that beside the picker and let the user choose **Stop** or wait for the turn to finish.
3. **Stop** stops the current turn and pauses dispatch for this Worker. Keep the draft, partial reply, worktree, and queued messages. Show **Stopping…** until the Host confirms the stop, then show **Stopped by you**. The user can continue with the existing model or send a new turn with a different one. An explicit **Resume Worker** can continue the queue when permitted.
4. Sending freezes the choice on that message. Already accepted messages retain their selection and queue order. A pending switch tied to a queued message remains visible after reconnect or reload. Resuming without a message keeps the effective selection and respects choices already saved with queued messages.
5. Place one permanent marker immediately above the first turn confirmed to use the new selection. Use **Model changed** for a model change and **Runtime handoff** for a runtime change. Include both runtime and model names on each side. If the change is rejected before dispatch, keep the current selection, show the reason, and let the user recover the unsent text. An uncertain dispatch shows its unresolved state without claiming a successful switch.

## Stop and escalation policy

| Outcome | Worker chat | Leader |
| --- | --- | --- |
| Confirmed manual stop | Show **Stopped by you** and keep the Work Slice paused until the user explicitly resumes it. | No automatic notification or reassignment. |
| Confirmed stop requested as part of a handoff | Keep the pending marker and continue only after the requested transition is safe. | No automatic notification. |
| Recoverable provider interruption | Show the interruption and recovery state. | Wait for normal recovery. |
| Provider failure that leaves the Work Slice blocked | Show the blocker and its recovery action. | Notify once for the unresolved blocker. |
| Stop with an uncertain dispatch or unconfirmed process exit | Show what is uncertain and hold further dispatch on the checkout. | Keep a manual pause in force. Escalate a genuine unresolved blocker separately from the click that requested the stop. |
| User chooses **Ask Leader for help** | Record the escalation in the chat. | Notify with the Work Slice and the reason for the request. |

Persist the initiator and reason before signalling the provider. If completion wins the race, keep the completed reply and pause the next dispatch. The same rule must survive a Host restart. Automatic recovery and ordinary **Resume All** skip user-paused Workers. Explicit Worker resume clears the user pause subject to the existing process, permission, and dispatch checks.

## Implementation sequence

### 1. Separate manual stop from provider failure

Extend the existing [Worker controls](../../apps/host/src/worker_execution/http.rs) and [settlement and recovery](../../apps/host/src/worker_execution/store.rs). Reuse pause and process-ownership checks. Durable user intent must stay distinct from generic shutdown, process failure, and cancellation of an entire attempt. Keep the existing finish-chat operation for explicitly closing chat. Drive Leader escalation from a confirmed Work Slice blocker or an explicit user request, with durable deduplication across polling and restart.

### 2. Switch models within the current runtime

Extend the [Worker message and transcript contract](../../apps/host/src/workers/chat/wire.rs) and [Worker chat dispatch](../../apps/host/src/worker_execution/chat.rs). Keep the attempt’s original configuration for provenance. Persist the effective selection for each accepted dispatch, and bind a message’s frozen selection to its request identity. Messages sent by older clients inherit the Worker’s selection when accepted. A replay with the same input returns the same result, even after a model or catalog change. A changed selection under the same request ID conflicts.

Validate the destination against the current Worker capability, runtime and account configuration. Revalidate before dispatch when the catalog changes. Apply the chosen configuration at the provider’s supported turn boundary and retain the native session when the adapter can verify it. Start conformance with Codex and Pi, then qualify Vibe and Antigravity separately. Expose a destination only after that adapter can prove the selected model and session continuity. Record the before/after selection with the confirmed turn so the Client can render the marker from the transcript, including after reopening. Keep dispatch uncertainty visible and reuse the existing protections against duplicate sends.

### 3. Hand off between runtimes

Require explicit confirmation to start a new provider session. Keep one user-visible Worker chat and the same Work Slice and worktree. Preserve the old session and transcript as history, with distinct provider-session identities behind that conversation. Check the [attempt-scoped chat contract](shared-chat-contract.md) before implementation. If the lifecycle needs a successor attempt, link the two in the read projection and keep the existing permissions, attempt detail and integration semantics.

Prove the source has stopped and released the checkout before the destination starts. Start the destination with the approved Work Slice context, specification references, and a bounded transcript and worktree checkpoint. Keep the current permission mode and evaluate it against the destination’s capabilities. Preserve pending user messages and their saved selections. If a queued message targets the outgoing runtime, require it to finish or be explicitly resolved before the handoff. If startup fails before a turn is dispatched, keep the history and pause available for **Retry handoff** or **Continue with previous runtime**. If dispatch may have happened, reconcile the destination before another start is allowed.

### 4. Connect the shared Composer and preview

Reuse the [shared Composer](../../apps/client/src/domains/chat/components/ChatComposer.tsx) and the [Worker conversation state](../../apps/client/src/domains/workers/chat/useWorkerConversation.ts). Keep the pending line beside the composer. Put the permanent marker in the transcript with a stable event identity and chronological placement. Historical attempts and closed chats display the recorded selections and markers. Add release-preview fixtures for a running turn with a pending choice, a manual stop, a confirmed same-runtime switch, and a runtime handoff.

## Acceptance checks

- A manual Stop preserves the partial reply, draft, worktree and queue, and keeps the Leader quiet through a Host restart. A provider failure that blocks progress reaches the Leader once. The user can explicitly ask the Leader for help after stopping.
- A turn already streaming finishes with its original model unless the user stops it. Two queued messages with different selections retain their choices and order after a restart. Recoverable failures and ambiguous HTTP retries never silently change the selected model or replay a provider dispatch.
- The native Client shows from → to while pending. The permanent marker appears once and directly above the confirmed turn after reload. Failed or abandoned switches leave the current model and existing transcript intact.
- A runtime handoff preserves visible history and checkout changes. Verify that the two sessions never own the checkout at the same time. Cover unsupported destination, stale attempt, pending permission, unconfirmed process exit, and destination startup failure.
- Verify the Host through the Worker HTTP and execution tests, then run real-adapter conformance for each enabled provider. Verify the Composer and marker in the native Linux Client using the release preview.
