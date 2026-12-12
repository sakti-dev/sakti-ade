# Mission proposal and approval

**Status.** Planning draft. Finish the Project exploration handoff before packaging or implementing this slice.

The implementation batch now uses the [frozen parallel services contract](../../plans/parallel-plan-services.md) and executable Agent/Mission types. That contract supersedes tentative wire shapes and implementation-order assumptions in this interview draft; its independent service Ports allow parallel work before final integration.

## First demo

Ask global Plan to propose one change spanning the API and desktop Projects. Review the proposed outcome, repositories, base branches, and acceptance check. Choose **Approve Mission** once. The same Mission opens from both Project entries and starts in **Specify**, with the brief and findings available to its Leader. [Product model](../../architecture/product-model.md)

## Proposed contract

- Exploration has its own durable identity, linked to its originating Plan turn. Follow the [scoped exploration contract](../../plans/scoped-exploration-record.md) before freezing this Mission contract. A proposal should record the explicit Exploration IDs whose findings informed it; do not infer evidence from nearby chat messages. Mission membership and approval base commits remain separate from exploration scope and pinned evidence commits.
- A proposal records its originating Plan turn, objective, constraints, acceptance check, and participating Project IDs with their base branches. Keep exploration commits as evidence. Resolve and record the proposed base commit for each branch before approval so the user can see the intended starting point.
- Approve one exact proposal revision. If the proposal was edited, a Project is unavailable, or a base branch moved, show what changed and require review of the refreshed proposal. A repeated approval of the same revision returns the already created Mission.
- Create the Mission, its Project memberships, and its initial brief in one Host transaction. Use one Mission ID, one conversation identity, and one initial **Specify** state across all participating Projects. Persist the accepted proposal independently of later edits to Plan history.
- Keep approval limited to creating a durable Mission and opening Specify. Build approval remains the boundary for creating worktrees and projecting the specification. Scheduler work and merge stay in their respective milestones. [Host data](../../architecture/data.md)

## Implementation order

1. Integrate and verify Project exploration. Review the implemented Project identity, persisted Plan turn references, scope and commit provenance, and route and migration boundaries against the exploration handoff.
2. Define and review the Mission proposal and approval contract against that baseline. Settle how a proposal references a Plan turn and how the Host resolves base branches separately from the commits used as exploration evidence. Record the endpoints, field types and meanings, state transitions, errors, idempotency, and compatibility in `docs/architecture/protocol.md`. Add representative JSON under `tests/fixtures/protocol/mission/` and check the Rust wire types in `crates/protocol/src/mission.rs` against those fixtures.
3. Package Host and Client work from the same verified contract snapshot once the user authorizes implementation. Each handoff states its writable paths. The Client can build against a stub serving the shared fixtures while the Host implements and tests the real routes. Keep the shared contract under one owner and coordinate any changes before either patch relies on them. Until then, product behavior and acceptance examples can be refined in this draft.
4. Integrate both patches and run the end-to-end approval flow against the real Host. The shared fixture cases should include successful approval, duplicate approval, and stale revision or moved base.

| Area | Proposed ownership |
| --- | --- |
| Contract owner | Own `crates/protocol/`, `docs/architecture/protocol.md`, and `tests/fixtures/protocol/mission/`. Publish one baseline for both implementation handoffs. |
| Host | Own `apps/host/` and `scripts/smoke-mission.sh`. Implement the routes, proposal and membership storage under `apps/host/src/mission/`, and atomic approval. Exercise the real responses against the contract fixtures. |
| Client | Own `apps/client/` and `DESIGN.md`. Build scope review, **Approve Mission**, and the **Specify** entry view against the fixtures. Validate the wire data at the Client API boundary. |

The integrator owns shared root files such as `Cargo.toml`, `Cargo.lock`, and `flake.nix` if either patch needs dependency changes.

## Acceptance

1. Approving a proposal with two Projects creates one Mission. Both Project entries open the same Mission and show the same brief after a Host restart.
2. Two simultaneous approvals of the same revision return one Mission ID. A stale revision or changed base produces a reviewable conflict without creating a Mission.
3. A one-Project proposal follows the same flow. Global Plan remains available with zero Projects.
4. Approval leaves repository refs and working trees untouched and starts a real Leader turn in Specify using the approved brief and linked findings. Build and worktree creation remain later boundaries.

## Settled interview decisions

- Plan prepares a draft proposal card automatically once it has enough information; no separate Prepare proposal button is required. Only explicit user approval creates a Mission.
- Approving a Mission starts its Leader in Specify with the accepted brief and available Exploration findings. Opening a static brief alone does not satisfy this milestone.
- Exploration is optional. A sufficiently clear task can become a proposal without research. When research informed the proposal, preserve explicit links to its findings.
- If the Leader cannot start, retain the approved Mission in Specify, show the failure, and offer retry on that same Mission. Never create a replacement Mission for a start failure.
- Before approval, scope changes revise the existing proposal card. Preserve prior revisions and require approval of the displayed current revision.
- With zero registered Projects, Plan can continue discussion and help register, clone, or initialize repositories. An approvable proposal requires concrete registered Projects and resolvable base branches; do not silently create repositories merely to satisfy this prerequisite.
- For existing repositories, suggest their default branches and display them per Project before approval. Users can change them. An ambiguous default requires clarification; never silently substitute the currently checked-out feature branch.
- The Leader may choose agent configurations per Work Slice rather than being locked to one model per phase. Explicit user selection and the scope of the Leader's discretion still need a contract.
- Agent mention syntax (for example `@Antigravity @Codex @Claude`) and saved preferences are under investigation against ETA source. The user proposed learning favorites from usage frequency; ranking, persistence, and multi-recipient execution semantics remain open. Do not treat these as implemented ETA behavior or a frozen Sakti design.
- Learned suggestions use explicit user selections; automatic Leader assignments must not increase a user-preference score. Pinned favorites take precedence over learned rankings. Persist preferences and usage history in the Host database. Multi-agent mention execution semantics remain undecided.
- Agent setup requires zero profiles. Discover available installed/configured agents, offer a simple picker, and use the selected agent's supported defaults for model/options. Preserve an existing explicit user default; do not invent provider credentials or silently substitute an unavailable agent.
- Advanced model/options remain collapsed in the normal picker. Users can optionally save a chosen combination with **Save as profile**; reusable profiles are shortcuts, not prerequisites or persistent bot identities.
- The Leader chooses from available agents and optional saved profiles per Work Slice. Users can override through the same picker. Phase-to-profile mappings remain optional advanced defaults, never mandatory assignments.
- This flexible assignment model is sufficient for the current goal. Persistent Bot homes/conversations and multi-agent mention routing are not required for this milestone. Learned favorites initially rank picker suggestions rather than silently changing configured defaults.

## Detailed contract draft

This section is a proposed boundary for review, not a frozen handoff. No runtime
or shared protocol changes are authorized by this planning document. Keep work
here while the Exploration contract is being integrated.

### What the user approves

A proposal shows its title, objective, constraints, shared acceptance criteria,
participating Projects, each Project's full local base branch and resolved commit,
and links to the completed Explorations that informed it. One approval covers the
whole scope. Approval creates a durable Mission in Specify and opens its shared
conversation. It does not imply the technical specification is finished.

Changing a proposal replaces its current revision, preserving old revisions for
audit. An approved proposal is immutable. Changing approved Mission scope needs
a separate scope-approval flow in a later milestone; editing the old proposal must
never silently expand an existing Mission.

### Proposed wire declarations

These TypeScript declarations describe exact proposed JSON shapes, independent
of the future Rust implementation. Every field is required; nullable fields are
explicit null. UUIDs are normalized lowercase. Reuse Project identity from the
registry and Exploration identity from the incoming contract.

```ts
interface ProposalProject {
  project_id: string;
  name: string;
  base_branch: string; // full local ref, e.g. refs/heads/main
  base_commit: string; // resolved full Git object ID, not client-supplied
}

interface ProposalContent {
  title: string;
  objective: string;
  constraints: string[];
  acceptance_criteria: string[];
  projects: ProposalProject[];
  exploration_ids: string[];
}

interface MissionProposal {
  proposal_id: string;
  origin_request_id: string;
  revision: number; // positive integer, starts at 1
  status: "draft" | "approved";
  content: ProposalContent;
  mission_id: string | null;
}

interface MissionBrief {
  title: string;
  objective: string;
  constraints: string[];
  acceptance_criteria: string[];
  exploration_ids: string[];
}

interface Mission {
  mission_id: string;
  conversation_id: string;
  proposal_id: string;
  proposal_revision: number;
  phase: "specify"; // only this milestone; future phases extend the contract
  brief: MissionBrief;
  projects: ProposalProject[];
}

interface CreateMissionProposal {
  request_id: string; // client operation UUID for idempotency
  origin_request_id: string;
  title: string;
  objective: string;
  constraints: string[];
  acceptance_criteria: string[];
  projects: { project_id: string; base_branch: string }[];
  exploration_ids: string[];
}

interface ReviseMissionProposal {
  request_id: string;
  expected_revision: number;
  content: Omit<CreateMissionProposal, "request_id" | "origin_request_id">;
}

interface ApproveMissionProposal {
  revision: number;
}

interface ApprovalResult {
  proposal: MissionProposal;
  mission: Mission;
}

interface ProposalConflict {
  code: "stale_revision" | "base_changed" | "proposal_approved";
  proposal: MissionProposal;
  changed_projects: {
    project_id: string;
    expected_commit: string;
    current_commit: string | null;
  }[];
}
```

A proposal has one to eight distinct Projects and at least one nonblank acceptance
criterion. Require nonblank title/objective; no default branch inference during
approval. Sort membership by Project ID; duplicate memberships are invalid rather
than resolved by taking the first branch. Branch refs must be valid local
`refs/heads/...` names and resolve to commits in the registered checkout's common
repository. Never fetch, checkout, update refs, or accept shell fragments as refs.
Evidence commits can differ from base commits and are labeled separately.

Exploration references may be empty: read-only research is useful but must not
be mandatory for every Mission. A referenced Exploration must exist and be
completed. It can span Projects outside the proposed Mission; do not silently add
its scope to Mission membership. Snapshot the approved brief and membership;
retain immutable referenced Exploration records for evidence. No automatic
delete/archive of evidence belongs in this slice.

### Proposed routes and errors

| Request | Success and identity |
| --- | --- |
| POST /v1/mission-proposals | 201 MissionProposal; exact repeated request_id returns 200 with the same proposal's current state |
| GET /v1/mission-proposals/{id} | 200 current MissionProposal |
| GET /v1/mission-proposals?origin_request_id={id} | 200 {"proposals":[...]} in durable creation order; empty is valid |
| PUT /v1/mission-proposals/{id} | 200 revised MissionProposal; expected_revision must match |
| POST /v1/mission-proposals/{id}/approval | 201 ApprovalResult, or 200 for an already successful approval of that revision |
| GET /v1/missions/{id} | 200 Mission |
| GET /v1/missions | 200 {"missions":[...]} in durable creation order |

All responses are JSON with `Cache-Control: no-store`. Except for the explicit
conflict payload above, errors have one field, `{"code":"..."}`:

- 400 `invalid_request`: malformed UUID, invalid fields/ref shape, duplicate
  membership, invalid revision, or violated count/text limits.
- 404 `proposal_not_found`, `mission_not_found`, or `origin_turn_not_found`.
- 409 `request_id_conflict`: reuse of a create/revise operation UUID with another
  normalized payload or operation target.
- 409 `stale_revision`: current proposal differs from the reviewed revision;
  include current proposal and an empty changed_projects array.
- 409 `proposal_approved`: mutation of an approved proposal; include current
  proposal and an empty changed_projects array.
- 409 `base_changed`: branch tip differs from the proposal snapshot; include the
  unchanged proposal and changed_projects, with null current_commit for a removed
  branch. Create no Mission and do not silently refresh or approve the proposal.
- 422 `unknown_project`, `project_unavailable`, `base_unavailable`, or
  `exploration_unavailable`: invalid new references or unavailable evidence.
- 413 `request_too_large`: enforce body/text limits before model or Git work.
- 503 `store_unavailable`.

Define exact text, array and body limits with fixtures before freezing; reuse
existing UTF-8 budget conventions. Limit list endpoints or specify pagination
before publishing their executable contract.

### Revision, replay, and branch movement

Persist successful create/revise operation identities and canonical payloads.
Resolve replay before revalidating mutable branches/evidence. Successful revision
replay returns the proposal's current state, not a second revision. A new
revision increments once, even if two Clients submit simultaneously. A conflict
has no mutation. Revision is a safe JSON integer; overflow is an error.

For approval, look up a successful (proposal_id, revision) first: a lost response
must recover the original Mission even if branches moved afterward. Otherwise
check the exact current revision and revalidate Projects and branch tips. If
bases changed, the user reviews the change and explicitly refreshes the proposal
through revision, then approves that new revision. Approval itself never edits
what was presented to the user.

Git and SQLite do not share a transaction. Read branch tips immediately before
the database transaction, then compare the proposal revision inside the
transaction. Record the exact validated commits in the Mission. A branch moving
after validation cannot change those recorded commits. Build approval must check
bases again before creating worktrees; do not claim approval locks Git refs.

Within one SQLite transaction, create the Mission, its Project memberships,
conversation identity and initial brief, and mark the proposal approved with its
Mission ID. A uniqueness constraint on proposal_id prevents two Missions from
concurrent approvals. Failed writes roll back all records. Publish success only
after commit. Restart and duplicate requests recover the same Mission.

### Specify boundary and Client navigation

Every participating Project points to the same Mission ID/conversation. Switching
Projects changes repository views, not the Mission identity. The initial Specify
view shows the accepted brief and evidence. Approval must durably request the
first real Leader turn; the dispatch and recovery contract still needs to be
settled. It must not show the Leader as running before an actual durable agent
attempt exists. Specification revision approval, Build, and worktree creation
remain subsequent slices.

Proposal links stay in Plan, with a visible revision and status. The Client sends
the displayed revision on approval, disables repeated clicks while pending, and
recovers lost responses by reloading the proposal. A disabled button is only UX;
the Host's transactional identity rules provide correctness.

### Next decisions before a handoff

1. **Automatic proposal production:** the trigger is settled, but its mechanism
   remains open. The current ACP path only produces visible answer text. Define
   the validated structured-output stage or tool boundary that creates a draft;
   never parse arbitrary prose as approved scope.
2. **Leader start failure and recovery:** approval starts a real Leader turn.
   Settle durable dispatch, unavailable harness behavior, and restart recovery
   without creating duplicate Missions or silently losing the requested turn.
3. **Bounds and recovery fixtures:** freeze exact limits, list pagination, draft
   creation after origin-turn failure, and Client conflict/reload examples.

Once those decisions are settled and Exploration runtime is ready, publish the
shared Mission types/fixtures in a contract-only task. Do not distribute parallel
Host/Client implementation prompts against these still-proposed declarations.
