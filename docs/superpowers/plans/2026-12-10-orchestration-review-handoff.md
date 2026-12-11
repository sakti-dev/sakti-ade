# Durable orchestration completion and review handoff — implementation plan

> Execute inline with executing-plans, no delegation. Each numbered slice is a red → green test cycle and one logical commit.

**Goal:** After the last required slice merges, reliably close the run and hand the Mission to Adversarial Review without repeating worker work. Make any stalled handoff diagnosable by run ID.

**Architecture:** Persist completion and the obligation to request review together in SQLite. Deliver that obligation from the server, independently of the completing worker's MCP request. Use a durable, run-keyed identity for the first review turn; a Mission phase change is not proof of delivery.

**Tech stack:** Existing server, Effect, SQLite/Drizzle, Vitest. No new external service.

## Evidence and boundaries

- Incident: run `22864889-585b-41ea-bc5d-0b1c7105795d`: five completed tasks with artifacts; run still running with no completion timestamp. The last logged call was `ui-adaptations:1` invoking `complete_task`. The uncorrelated receipt is not a failed merge. The exact point where execution stopped is unknown.
- In `packages/server/src/orchestration/dag-scheduler.ts`, task settlement precedes worker release, snapshot broadcast, run completion, and verify request. Terminal reconciliation currently repairs failures, not all-success runs.
- In `packages/server/src/hub/chat-hub.ts`, the scheduler callback logs and absorbs verification errors. The verify transition writes the phase before launch, and a busy Mission uses an in-memory `pendingVerifies` set. Moving one callback earlier won't cover these gaps.
- Preserve ADR-0005: no automatic resume of interrupted worker attempts. No change to review approval, remediation rounds, human dismissal, dynamic DAG editing, or the target project's setup. Never experiment on the live DB.

## 1. Make the last merge settle the run atomically

- [ ] In `packages/server/src/orchestration/__tests__/dag-scheduler.e2e.test.ts`, extend the existing join-and-verify scenario: block the final worker release with a test latch and inspect SQLite before releasing it. Expect the final artifact, completed run, completion timestamp, and exactly one pending review handoff. Confirm this fails before implementation.
- [ ] Add a migration in `packages/server/src/db/db.ts` and matching schema in `schema.ts` for a handoff row keyed by run ID, with delivery state, review-turn identity, attempts, timestamps and last failure category. Do not infer pending handoffs for historical completed runs in the migration.
- [ ] In `orchestration-store.ts`, finalize inside the existing task/artifact transaction. Require an eligible run and a nonempty set of completed non-verify tasks (including any wire task); preserve the current completion rule. Guard the run status change and unique insert. Use the same primitive for reconciliation. Schedule server-owned delivery after commit; do not make cleanup or WebSocket delivery prerequisites.
- [ ] Store tests: concurrent/duplicate completions produce one handoff; injected rollback leaves neither a completed run nor orphan intent; nonfinal, failed and interrupted cases do not emit one. Pass tests and commit.

## 2. Deliver the review request durably, without duplicate reviewers

- [ ] Add hub tests for an idle Mission, busy Leader, and restart after setting phase to verify but before turn launch. Assert one durable review request and one initial review turn for this run. Fail first.
- [ ] Refactor the orchestration-specific path in `hub/chat-hub.ts`: persist the run-keyed review reservation and correlate it with the turn in history before dispatch. Replace reliance on `pendingVerifies` for this path; keep manual review and subsequent rounds independent. If the Mission is busy, leave delivery pending and drain on turn end. Return explicit accepted/deferred/failed outcomes instead of swallowing errors.
- [ ] Use a single server-owned drainer per Mission with transactional claiming, startup reclaim of abandoned claims, bounded retries/backoff and a visible actionable failure on exhaustion. Recheck Mission phase, run ownership and review identity on each delivery. A previously accepted request is not a reason to start a second turn. Never roll back approved, dismissed, superseded or finished work.
- [ ] Crash tests: before claiming, after reserving, and after turn creation before acknowledgment. Reconcile against persisted turn identity. If external provider acceptance is ambiguous and cannot be verified, surface it for intervention rather than sending a duplicate. Pass tests and commit.

## 3. Repair the existing stuck-run shape

- [ ] Seed an incident-shaped fixture: current running DAG, five completed tasks/artifacts, no live attempts, Mission still in build. Boot twice and run the periodic reconciliation pass; expect one completed run and one review request, zero worker dispatches and no new attempts or Git merges.
- [ ] In `dag-scheduler.ts`, reconcile after boot recovery and on a bounded periodic pass. Repair eligible all-success runs even when no attempts were reaped. Drain pending handoffs independently of active-run selection: their run is already completed. Do not infer missing handoffs from arbitrary old completed runs or bypass the human restart gate.
- [ ] Add negative tests for empty graph, unfinished wire task, failed task, interrupted run, and superseded Mission run. Pass tests and commit.

## 4. Log the boundaries and verify end to end

- [ ] Add structured server events for task settlement committed, run completion committed, release started/finished/failed, snapshot broadcast failure, handoff pending/deferred/accepted/failed and reconciliation repair. Include run and Mission IDs, task/attempt IDs where applicable, duration and a sanitized failure category. An interrupted operation should have a start event even if no finish is possible. Never log prompts or credentials.
- [ ] Emit `run.finalization_missing` once per observed stuck state, with task counts and the last **known** stage. Clarify that `tool.receipt.uncorrelated` describes a missing call-ID association only. Test event ordering, correlation, non-repeating warnings, and a failed release/broadcast that cannot lose the handoff.
- [ ] Run `pnpm test`, `pnpm typecheck`, scoped Oxfmt/Ultracite checks and `git diff --check`. Do not run broad autofixes. Validate migration and recovery on an isolated SQLite backup with stubbed harnesses; no real workers, no live Mission changes. Commit.
- [ ] Desktop smoke test on a disposable Mission: final worker merges, no extra worker starts, Mission enters Review once. Restart with review queued behind a busy Leader; verify the request is not lost or duplicated. Confirm searching logs by run ID explains the outcome.

**Acceptance:** Success is a recorded merge, a closed run, and a traceable review handoff—not just a green task badge or a Mission phase flip. When delivery cannot safely complete, the operator sees what is pending or why intervention is needed.
