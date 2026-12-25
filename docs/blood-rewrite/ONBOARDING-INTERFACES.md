# Onboarding interfaces

The [Rust Onboarding contract](../architecture/protocol.md#project-onboarding)
defines the user-visible behavior. The interfaces in this document are
Blood domain types. The transport owner projects them onto Iroh envelopes.

## State and transcript

[Onboarding types and Store](../../apps/host-blood/src/projects/onboarding/types.blood)
use one durable Setup Mission per Project. The worker owns the coordinator
and test adapters. Start with an in-memory Store and a fake Agent Adapter.
If the real SQLite adapter needs schema or interface changes, report the
needs to the integration owner before editing shared files.

- `prepare` is atomic get-or-create. A retry returns the same Mission and
  saved permission mode. The coordinator resolves Project and default agent
  availability before creating a Mission. Reopening a saved Mission uses
  its existing state.
- `accept` commits a running turn and its start event before execution.
  Start is allowed once. Message requires prior Start. Reject a second
  running turn and an attempt ID already used by another turn. Reject
  `commit_existing:true` at the coordinator. A preflight token is metadata.
- `append_text` and `finish` check the active attempt. They commit transcript
  state with the associated journal event and advance the Mission cursor
  in the same transaction. Finish accepts a terminal status only. Recovery
  marks unfinished turns interrupted and preserves committed partial text.
- Keep journal sequence local to the Mission. The existing `PlanJournal`
  remains specific to `plan/captain`. Reuse event ordering semantics and the
  [Agent Adapter](INTERFACES.md) without sharing Plan's stream or Store.
- A selection change can affect the next run. It cannot modify an existing
  review, grant permission, or change the current attempt.

## Review and confirmation

[Checkout review types](../../apps/host-blood/src/projects/onboarding/review_contract.blood)
carry canonical checkout identity and the exact reviewed draft. The Git
adapter receives trusted paths from the Host's Project registry and
worktree owner. Public responses expose relative changed paths and the
diff. Keep absolute filesystem paths and Git common directory private.

- `preflight` and `capture` are read-only. Capture a single draft commit ID
  and the diff associated with it. Review identity binds Project, Mission,
  attempt, and proposal.
- The coordinator records an explicit confirmation for the exact current
  review. It constructs `ApprovedReview` from stored state and keeps
  confirmation separate from completion. Only the coordinator calls
  `Review.complete`. The wire layer never decodes `ApprovedReview` from
  client input.
- Use the saved current attempt and proposal to reject stale commands
  before calling Git. Do not use a preflight token as a confirmation.
  `Review.complete` rechecks the checkout, target, and draft at mutation
  time. A conflicting change keeps the draft. A replay of an already
  applied review returns the applied commit.
- The first fixture exercises the dedicated draft review and completion
  flow. Report the separate existing-checkout commit-confirmation behavior
  if its parity still needs an adapter. Keep production execution gated on
  tests for branch movement, stale reviews, and interrupted completion.

## File ownership

The integration owner keeps both interface files and Iroh entry points.
The session worker owns coordinator source and tests. The review worker owns
`review.blood` and `review_tests.blood`. Each may request contract changes
with a minimal failing case.
