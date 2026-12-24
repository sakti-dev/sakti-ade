# Worker status, background Explore, and report delivery

## Goal

Captain and the Leader can answer questions about active and completed Workers using current Host evidence. Explore and implementation Workers share observation tools. The Mission graph continues to track Work Slices, their dependencies, and which attempt produced each integrated change.

An Explore run recently completed with a 9,015-character final report. Captain got a truncated copy because the Host collected the first 8,192 characters of the entire stream, including progress updates. Preserve the final report separately and make it available to both the user and the parent agent.

## Sources and boundaries

- T3 Code selects the last nonempty assistant message for the result and offers paged transcript reads. Its background completion wake carries the task ID. Borrow result selection and the wake pattern. Sakti status reads leave completion delivery state alone. [Final report](/tmp/t3code/packages/provider-core/src/server/subagentProjection.ts:345) · [Completion wake](/tmp/t3code/apps/server/src/orchestration-v2/NotificationMailbox.ts:12) · [Paged reads](/tmp/t3code/apps/server/src/mcp/OrchestratorMcpService.ts:1440)
- Orca separates Worker discovery, status, and paged output. It distinguishes what the agent is doing from the state of its terminal. Borrow the scoped list, exact Worker lookup, and source-bound cursor. [Worker commands](/tmp/orca/src/cli/specs/orchestration-worker-specs.ts:67) · [Worker discovery](/tmp/orca/src/cli/specs/orchestration-worker-specs.ts:184)
- Reuse Sakti's role grants, chat streams, and attempt journals. The current Worker graph reads existing lifecycle evidence, and the integration receipt already ties a Work Slice to its winning attempt. [Worker graph](/home/eekrain/CODE/sakti-code-new/apps/host/src/missions/work_slices/toolkit.rs:484) · [Integration evidence](/home/eekrain/CODE/sakti-code-new/apps/host/src/missions/verify/store.rs:422)

## Agent-facing contract

```js
worker.list()
worker.status({ worker_id: "…" })
worker.read({ worker_id: "…", cursor: "…" })
subagent.run({ preset: "explore", task: "Trace the API", background: true })
```

| Identity | What it refers to |
| --- | --- |
| `worker_id` | A logical Worker the caller can observe. Stable across attempts and scoped by Host authority. Explore can reuse its existing run identity. Build needs an opaque logical Worker handle backed by its existing assignment and lineage. Confirm that mapping against persisted retries, model changes, and Leader takeovers before choosing its representation. |
| `attempt_id` | One execution. Status names the current one. A paged read remains pinned to the attempt it started with. |
| `slice_id` | Work Slice identity within the Mission graph. The graph keeps it across retries and takeovers. Worker observation calls take `worker_id`; display the assignment title. Explore can run without any slice. |

- **List** returns a bounded page of visible Workers with identity, title, kind, current state and last observed activity. Start with active or blocked work and permit fetching completed work. Define deterministic ordering and a next cursor. Use the authenticated conversation and selected Mission scope.
- **Status** returns a fresh snapshot with current attempt, provider/model when known, timestamps, the latest useful observed progress, and a blocker if present. Distinguish active work, waiting on approval or input, provider retry, failed or interrupted attempts, and completion. Report actual evidence or unknown. A quiet stream does not by itself imply a stall. For Build, keep integration state distinct from Worker completion and reflect Leader takeover.
- **Read** returns a bounded report page, pinned to one authorized Worker and attempt. Include an opaque continuation cursor when more data exists. The first read can default to the current or completed attempt. A changed attempt must leave an existing cursor on its original source or return a clear stale-cursor error. Keep transcript paging a distinct view if needed for investigating progress. Size pages against the serialized response and handle UTF-8 boundaries.
- **Launch** keeps the current synchronous `subagent.run` behavior by default. Background is explicit. It returns a `worker_id` after durable admission and leaves the originating conversation able to accept a new user turn. On completion, notify with identity and outcome. Teach the agent to check on a user request or completion notice and avoid repeated polling. Existing explicit Resume All rules apply after Host restart.
- **Authority** grants Captain access to its own subagents and Workers in the selected, authorized Mission. A Leader observes its own subagents and its Mission's Workers. Enforce the same checks for every page and for background delivery. Reads never start, stop, acknowledge, retry, or modify work. Preserve existing write and approval tools. Keep `orchestration.status()` for the Mission graph.

## Implementation details

- Captain's Project selection determines which Missions are visible. Every Mission member must be registered and selected. A Leader's Mission is fixed by its active turn.
- A launch receipt can include an exact `attempt_id` for `worker.read`. Subsequent pages carry the attempt and report revision in their cursor. The Host rechecks ownership on every call.
- Background Explore is available from Captain and the Leader for Project-scoped reads. Successful parent settlement keeps the admitted child running. The Host revalidates the original assignment, checkout, and provider before giving the child access. Completion updates the existing subagent activity in the parent chat. Recovery after restart still requires a provable dispatch boundary.

## Phases and red → green tests

Use existing HTTP and Code Mode entry points with real temporary Host storage. Script the provider boundary using the existing continuity fixtures. Assert tool results, child transcript replay, and Host-visible outcomes. Confirm the seams before implementation. For each phase, write one failing behavioral test, implement the smallest change that makes it pass, then add edge cases one at a time.

### 0. Pin identities and message boundaries

- Trace the Host's assignment, attempt, retry, takeover, and completion paths. Check the scopes and records available to Captain and the Leader, including conversations reopened after restart.
- Establish how Pi, Codex, and Vibe identify the visible final assistant message. Carry final-message evidence through the adapter boundary so transcript progress and tool-adjacent narration cannot masquerade as a final report. Handle providers that omit reliable boundaries conservatively. Capture fixtures for a streamed final, an empty terminal response, and a failure after partial prose.

### 1. Fix completed Explore results

- **First red test.** Through `subagent.run`, stream progress, a tool call, and a 9,015-character final report ending in a known finding. Verify that Captain receives the complete final report, the progress stays in child chat, and settlement uses the successful terminal response.
- Persist final output under the exact attempt independently of its preview. Keep partial output accessible on interruption, with its outcome and provider error. Preserve existing Explore consumers and stored rows. A legacy truncated result can only be recovered when the durable transcript provides reliable matching evidence.
- Return the final report inline when it fits the existing Code Mode delivery budget. For a large report expose a labeled preview and a usable read reference. Verify Unicode boundaries, report persistence after reopen, failure after partial prose, and a completed turn with no final report.

### 2. Deliver Worker discovery and live status

- **First red test.** Seed a Mission with a running Worker and one waiting for approval. Ask the Leader through Code Mode and assert each exact state. Query by open-ended user wording through list and then by ID through status.
- Back the shared projection with role-owned sources, rather than copying status into a second state machine. Add Explore, including completed and failed runs, through the same tool surface.
- Test a retry or model switch, Worker completed with integration still pending, Leader takeover, provider retry, and unknown last activity. Verify same-conversation visibility, cross-Mission denial even with a valid leaked ID, invalid selector handling, and no side effects from repeated reads. Keep Mission graph and dependency tests passing.

### 3. Make full reports retrievable

- **First red test.** Create a report larger than the inline Code Mode budget and recover the exact text across `worker.read` pages, including the final finding.
- Reuse an existing durable report or artifact boundary where it fits. Scope references to the authorized Worker and pin them to the immutable attempt or report revision. Test oversized Unicode, malformed cursors, cursor reuse against a different Worker, restart, and a new attempt arriving mid-read. Preserve failed-run diagnostics separately from preview text.

### 4. Allow background Explore

- **First red test.** Block a scripted Explore provider after it starts. Verify the launch returns its Worker ID, Captain can take another user turn and query its active state, and the child has only received one prompt. Complete the child and verify one durable completion notification and a readable report.
- Separate child ownership from the waiting tool call while retaining original authority, cancellation, containment, and launch limits. The original call ending successfully leaves the explicit background child running. Define how an explicit cancellation or revoked assignment settles the exact child, and ensure late output cannot overwrite a newer attempt.
- Test duplicate start receipts, concurrent children, parent reopening, completion when no parent turn is active, and Host shutdown before and after dispatch. Reopening displays the saved state, while approved recovery uses existing dispatch evidence and never offers an ambiguous prompt again.

### 5. Teach the tools and verify

- Update shared Code Mode descriptions and role guides with discovery → status → read examples. Explain when to use `orchestration.status()`, when a background launch is appropriate, and how to report observed activity and blockers honestly.
- Use the established shared chat/Worker activity surfaces for status and completion links. If wire changes are needed, test reconnect, existing history, and explicit cancellation.
- Run focused Forge Host tests for the public tool paths, continuity, and Mission scheduling and integration. Run Client checks and focused NSH tests for visible or wire changes. Verify a long Explore report using a real enabled provider when available. Record the actual commands and any provider limitations.
