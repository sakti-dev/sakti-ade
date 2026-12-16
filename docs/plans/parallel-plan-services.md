# Parallel Plan services: frozen implementation boundary

Status: shared contract for the integrated Exploration, Agents, and Mission services.
The Host serves these routes; model-backed execution requires a provisioned
managed Mistral Vibe installation and provider authentication. This document takes precedence
for this batch over the older Mission planning draft's tentative flattened shapes.
Existing wire sources remain authoritative: `crates/protocol/src/{exploration,agent,mission}.rs`.
Shared examples live in `tests/fixtures/protocol/{exploration,agent,mission}/`.
No worker may modify these contracts or shared fixtures during the batch.

## Product scope

Plan remains global and works with zero Projects. Exploration has its own durable
record and card. An automatically prepared Mission proposal names one to eight
Projects; explicit approval creates one Mission in Specify and durably requests
its Leader's first turn. Leader startup failure leaves that Mission in Specify
with an explicit retry. No Build/worktrees/scheduler/merge or multi-agent mention
routing belongs in this batch.

Agent setup requires no profile. Use supported runtime defaults; advanced model
and options are optional. **Save as profile** saves a reusable configuration.
Phase mappings and Work Slice assignment are future consumers of these choices,
not a reason to build a scheduler now. Rankings only suggest, never silently
change a configured default. Count explicit user picks, not automatic selection.

## Shared wire shapes

The exact Rust declarations are executable definitions, not pseudocode. Nullable
fields serialize as explicit null. No fields default to missing unless the legacy
Exploration/Plan contract already allows it. TSX validators must validate required
key presence, UUIDs, enums, limits and cross-field invariants; serde derives only
validate structure and enum values. DTOs may deserialize absent Option fields;
this is not permission for the Host to emit incomplete responses.

- `AgentConfiguration`: stable `agent_id`, nullable `model`, string-to-string
  `options`. Null model and empty options mean supported runtime defaults.
- `AgentSelection`: configuration snapshot plus nullable `profile_id` provenance.
  Editing/removing a profile must not mutate a saved Mission configuration.
- `AgentDescriptor`: stable runtime identity, display name, availability, known
  models and enumerated option descriptors. No free-form executable paths or
  secrets cross this boundary. Empty model catalog means default-only.
- `MissionBrief`: title, objective, constraints, acceptance criteria, evidence IDs.
- `ProposalInput`: brief, Project/ref pairs and nullable Leader override.
- `MissionProposal`: identity, origin Plan turn, revision/status, brief,
  Host-resolved Project/base snapshots, nullable Leader override/Mission ID.
- `Mission`: one ID/conversation, approved revision/brief/membership, effective
  Leader selection snapshot and durable Leader attempt. Phase is Specify only.
- `ApproveMissionProposal`: revision AND the effective Leader selection displayed
  for approval. A runtime/default change must not secretly replace this selection.
- `LeaderAttempt`: attempt UUID, queued/running/completed/failed/interrupted,
  visible partial reply and nullable existing PlanTurnErrorCode.

For this batch model/options are catalog-validated encoded strings, not arbitrary
JSON or guessed provider parameters. Runtime default need not be represented by
an invented model ID. Preserve user overrides; unavailable selections produce
visible errors, never silent substitutions.

## HTTP boundary

All success/error responses are JSON and `Cache-Control: no-store`. Unknown routes
remain 404. Existing health protocol/version and Plan submission payload stay v1.

### Exploration

Follow `docs/plans/scoped-exploration-record.md`: GET
`/v1/explorations/{id}` returns 200 Exploration; 400 invalid_request,
404 exploration_not_found, 503 store_unavailable. Existing PlanTurn responses
always emit exploration_id (null for unscoped turns). Client accepts the field's
absence from a legacy Host as null.

### Agents

| Request | Body | Success |
| --- | --- | --- |
| GET /v1/agents | none | 200 AgentCatalog |
| GET /v1/agent-profiles | none | 200 AgentProfiles |
| POST /v1/agent-profiles | CreateAgentProfile | 201 AgentProfile, exact replay 200 same profile |
| GET /v1/agent-preferences | none | 200 AgentPreferences |
| PUT /v1/agent-preferences | UpdateAgentPreferences | 200 AgentPreferences |
| POST /v1/agent-preferences/selections | RecordAgentSelection | 200 AgentPreferences |

Preference update replaces explicit default and pinned ID set at expected_revision;
selection recording increments that agent's explicit_selections once per operation
UUID, saturating u32. Both increment revision with overflow rejected, and preserve
operation identity across Host restart. Replay is checked first; updates replay
the current preferences without incrementing again. A reused UUID with another
canonical payload/route conflicts. Ranking order: pinned first, manual count
 descending, agent_id ascending tie break. Do not persist percentages or infer
success from how often an agent runs.

No delete/update profile route in this first slice; **Save as profile** is create.
No phase preference UI, analytics collection, bot identity, or credential editor.

Errors are `{ "code": "..." }`: 400 invalid_request; 409 request_id_conflict or
stale_revision; 413 request_too_large; 422 unknown_agent, agent_unavailable,
unsupported_configuration, or profile_mismatch; 503 store_unavailable.
Profile provenance must match its stored configuration when newly selected.
Pinned IDs may remain stored while their known runtime becomes unavailable.
Default/profile persistence is allowed for known supported-but-unavailable
runtimes, but execution validation rejects them until available. Unsupported
adapters cannot be selected for execution or newly saved profiles.

### Missions

| Request | Body | Success |
| --- | --- | --- |
| POST /v1/mission-proposals | CreateMissionProposal | 201 MissionProposal; replay 200 current proposal |
| GET /v1/mission-proposals/{id} | none | 200 MissionProposal |
| GET /v1/mission-proposals?origin_request_id=UUID&limit=N&after=CURSOR | none | 200 MissionProposals |
| PUT /v1/mission-proposals/{id} | ReviseMissionProposal | 200 MissionProposal |
| POST /v1/mission-proposals/{id}/approval | ApproveMissionProposal | 201 ApprovalResult; exact approved revision/selection replay 200 |
| GET /v1/missions/{id} | none | 200 Mission |
| GET /v1/missions?limit=N&after=CURSOR | none | 200 Missions |
| POST /v1/missions/{id}/leader-retries | RetryMissionLeader | 202 Mission; exact replay 200 current Mission |

List limit defaults 50, valid 1..100. Cursors encode durable positive sequence IDs;
invalid/mismatched origin-filter cursors return 400. Emit null next_cursor when no
more rows. Never silently truncate visible results without a continuation cursor.

Simple errors `{ "code": "..." }`: 400 invalid_request; 404 proposal_not_found,
mission_not_found, origin_turn_not_found; 409 request_id_conflict,
leader_attempt_conflict; 413 request_too_large; 422 unknown_project,
project_unavailable, base_unavailable, exploration_unavailable, origin_turn_not_completed,
agent_unavailable, unsupported_configuration, profile_mismatch, selection_required;
503 store_unavailable. Shared conflict DTO `ProposalConflict` is HTTP 409 for
stale_revision, base_changed, proposal_approved. It includes current proposal and
changed_projects (empty except base_changed). Removed refs have current_commit null.
A repeat approval with different selection returns request_id_conflict and never
mutates an existing Mission.

Approval validates a known supported configuration and profile provenance, but
temporary provider/executable unavailability is a Leader start failure on the
created Mission, not a reason to lose the approved Mission. Wire validate_agent
to `Agents::validate(selection, false)` for approval. Execution performs the
availability check and records harness_unavailable on the durable attempt.
If no override/default exists, suggest the sole supported available runtime with
null model/empty options. If there are several or none, require an explicit
selection; never silently choose another runtime after approval.

### Bounds

All operation IDs/reference IDs are lowercase normalized UUID v4. Agent IDs match
`[a-z][a-z0-9-]{0,63}`. Bodies at most 64 KiB UTF-8. Profile names and Mission titles:
1..128 bytes, nonblank, no control characters. Objective at most 8 KiB, nonblank.
Constraints 0..32, criteria 1..32, each nonblank and at most 2 KiB. Total brief
at most 32 KiB serialized UTF-8. Exploration refs 0..32 distinct UUIDs. Projects
1..8 distinct IDs; duplicate Project/ref entries are invalid. Options 0..32 keys,
keys 1..64 bytes, values at most 256 bytes; both must match advertised choices.
Model IDs at most 256 bytes, catalog matched. Catalog at most 128 runtime entries,
256 models/32 options per runtime, 64 values per option. Profile limit 128 per Host;
creation beyond returns 409 profile_limit_reached. Pinned set at most 128 IDs.
Revisions/counters are u32; revision overflow returns 409 revision_exhausted.
Malformed semantic fields return 400; exceeded body/text budgets return 413.
No shell evaluation of refs/options/text. Never expose stderr, credentials or
private checkout roots through new Mission/Exploration error bodies.

## Cross-service interfaces and parallel assembly

Each task builds a separately testable service and view. The integrator wires
services together after all patches; no worker edits another worker's source.
The integration acceptance belongs to the integrator, not to fixture-only tests.

### Exploration-owned Plan interface

Keep existing public(crate) Plan methods. Add:

```rust
pub(crate) async fn exploration(&self, id: String)
    -> Result<Option<sakti_protocol::Exploration>, sakti_protocol::PlanHttpErrorCode>;
```

Malformed IDs are checked in the HTTP handler. None maps to the dedicated 404.
The Mission track gets immutable Plan snapshots and Exploration lookup through
injected callbacks, not access to private Plan SQL.

The project_location callback must validate the registered checkout identity and
Git common directory using existing Project logic before returning its canonical
root. Mission code resolves refs from that validated location only.

### Agents service seam

In `apps/host/src/agents/mod.rs`, export crate-visible cloneable `Agents` and:

```rust
pub(crate) fn open(data_dir: &std::path::Path) -> Result<Agents, String>;
pub(crate) fn router(service: Agents) -> axum::Router;
```

`Agents` exposes `catalog()`, `preferences()`, and `validate(selection:
AgentSelection, for_execution: bool)` as async methods returning respectively
`Result<AgentCatalog, String>`, `Result<AgentPreferences, String>`, and
`Result<AgentSelection, String>`. Error strings are the frozen simple error codes,
not human stderr. `validate` preserves the configuration, normalizes IDs and
validates profile provenance/availability; it never silently picks another agent.
No database/lock authority is acquired here: main holds the Host process lock.
Use `host.sqlite3` and require the integration-owned migrations already applied.

Mistral Vibe is the only execution adapter in this baseline. Discover its managed
installation/test override exactly as existing Plan does. Other runtime names may
be detected without execution, but mark unsupported until adapters exist; do not
run login/network/provider commands to make discovery look successful. Advertise
only model/options actually supported and discovered; default-only is valid.
Agents is configuration/discovery, not a new arbitrary process launcher.

### Mission service seam

In `apps/host/src/missions/mod.rs`, export crate-visible cloneable `Missions`,
`Ports`, `PortFuture<T>` and `open`/`router`:

```rust
pub(crate) type PortFuture<T> = std::pin::Pin<Box<dyn std::future::Future<Output = Result<T, String>> + Send>>;
#[derive(Clone)]
pub(crate) struct Ports {
    pub plan_snapshot: std::sync::Arc<dyn Fn() -> PortFuture<sakti_protocol::PlanSnapshot> + Send + Sync>,
    pub exploration: std::sync::Arc<dyn Fn(String) -> PortFuture<Option<sakti_protocol::Exploration>> + Send + Sync>,
    pub validate_agent: std::sync::Arc<dyn Fn(sakti_protocol::AgentSelection) -> PortFuture<sakti_protocol::AgentSelection> + Send + Sync>,
    pub default_agent: std::sync::Arc<dyn Fn() -> PortFuture<Option<sakti_protocol::AgentSelection>> + Send + Sync>,
    pub project_location: std::sync::Arc<dyn Fn(String) -> PortFuture<std::path::PathBuf> + Send + Sync>,
    pub run_leader: std::sync::Arc<dyn Fn(sakti_protocol::Mission, tokio::sync::watch::Receiver<bool>) -> PortFuture<sakti_protocol::LeaderAttempt> + Send + Sync>,
    pub prepare_proposal: std::sync::Arc<dyn Fn(sakti_protocol::PlanTurn) -> PortFuture<Option<sakti_protocol::ProposalInput>> + Send + Sync>,
}
pub(crate) fn open(data_dir: &std::path::Path, ports: Ports) -> Result<Missions, String>;
pub(crate) fn router(service: Missions) -> axum::Router;
```

`Missions` methods: `prepare_from_turn(turn: PlanTurn) -> Result<Option<MissionProposal>, String>`
and `run_pending(stop: watch::Receiver<bool>) -> Result<(), String>` (both async).
All callbacks own inputs and execute outside SQLite transactions. Error strings
are frozen error codes where mapping is required. Mock Ports provide all exact
fixtures, allowing this task to build independently of the other two services.
Own missing/unavailable callbacks must yield real failures, never invented results.

Assembly is implemented in `apps/host/src/services.rs`. It applies the Agents and
Mission schemas under the existing Host lock, starts the dispatcher, and records
proposal-preparation identities separately so reopening Host does not rerun every
historical message through the model. Failed/interrupted preparation is logged,
not silently repeated on every poll. A new completed Plan turn can prepare a new
draft. During the first installation, already completed history is marked skipped;
new completed turns are eligible for automatic preparation.

The prepare_proposal integration adapter is a separate isolated ACP structured
output pass using only the completed scoped turn and explicitly provided evidence.
It can return null when information is insufficient. Validate its JSON against
ProposalInput and registry/evidence/ref rules before saving any draft. No parsing
arbitrary prose into approved work; model output has no approval authority.
The concrete ACP adapter and Plan-completion hook are integrator-owned shared
wiring, not silently omitted from final acceptance. Once a scoped/unscoped Plan
turn completes, the hook calls prepare_from_turn; deduplicate by origin turn.
Revisions from later Plan turns require explicit target proposal identity; do not
infer a target from nearby prose. PUT supports reviewed UI revision meanwhile.

For initial Leader execution the integration adapter runs the supported managed
Vibe ACP turn in an isolated Mission context (brief and linked evidence), retaining
Plan's read-only tool policy during Specify. No repository writes or checkout
creation. A missing adapter/unsupported selection is visible failure. A future
implementation can extend adapters without changing profile identity semantics.
The first-turn adapter returns the supplied attempt ID with terminal state/text;
Missions owns dispatch, persisting running state and terminal updates. Partial
stream persistence is not provided by this return-only port: the first slice
commits the completed/failed returned text; killing mid-turn marks interrupted.
Do not claim streamed partial text survives Host crashes before it was committed.

### Client component seams

- Exploration: `src/explorations-api.ts` and `src/ExplorationCard.tsx`.
  `ExplorationCard(props: { explorationId: string }): JSX.Element`.
  Own Plan API parsing plus transcript placement.
- Agents: `src/domains/agents/AgentPicker.tsx` exports
  `AgentPicker(props: { value: AgentSelection | null; onChange(value: AgentSelection | null): void }): JSX.Element`.
  Also `AgentsSettings(): JSX.Element`. Export types from `src/domains/agents/api.ts`
  matching frozen Rust JSON exactly. No required profile creation, default/null
  choice remains possible; availability is explicit.
- Missions: `src/domains/mission/proposals/MissionProposalList.tsx` exports
  `MissionProposalList(props: { originRequestId: string; onOpenMission(id: string): void }): JSX.Element`.
  `src/domains/mission/MissionScreen.tsx` exports
  `MissionScreen(props: { missionId: string; onBack(): void }): JSX.Element`.
  Mission worker uses a local injected picker renderer with the AgentPicker props;
  no import of absent Agents task files. Export
  `setAgentPicker(renderer: (props: { value: AgentSelection | null; onChange(value: AgentSelection | null): void }) => JSX.Element): void`
  from `src/domains/mission/proposals/agent-picker.tsx`; tests inject a fixture-based picker.
  The integrator installs the real renderer once during bootstrap.

Client shared TS interface source for configuration/selection is the read-only
`contracts/agent-selection.ts` in this baseline; re-export it rather than duplicate
incompatible shapes. NSH imports compile this plain TS file normally.

## Ownership, migration and lifecycle

| Task | Writable implementation paths |
| --- | --- |
| Exploration | apps/host/src/plan/**; apps/client/src/domains/captain/plan-api.ts; apps/client/src/domains/captain/CaptainScreen.tsx; apps/client/src/domains/captain/ExplorationCard.tsx; apps/client/src/domains/captain/explorations-api.ts; apps/client/src/domains/captain/__tests__/Exploration.test.tsx; apps/client/src/__tests__/App.test.tsx; scripts/smoke-plan.sh |
| Agents | apps/host/src/agents/**; apps/host/tests/agents_service.rs; apps/client/src/domains/agents/**; apps/client/src/domains/agents/__tests__/Agents.test.tsx |
| Missions | apps/host/src/missions/**; apps/host/tests/missions_service.rs; apps/client/src/domains/mission/**; apps/client/src/domains/mission/__tests__/Missions.test.tsx |
| Integrator | apps/host/src/main.rs and http.rs; apps/client/src/App.tsx and nsh.json; DESIGN.md; root manifests/locks; shared docs/contracts/fixtures |

Exploration alone migrates legacy schema to user_version 2 per its existing plan.
Agents writes namespaced schema SQL in `apps/host/src/agents/schema.sql`, Missions
in `apps/host/src/missions/schema.sql`; neither claims user_version 3 independently.
Integrator adds migration 2->3 applying Agents SQL and 3->4 applying Missions SQL
under the existing process lock. Keep files deterministic, no user statements or
SQL interpolated from input. Tests apply their service's schema to an isolated
version-2 fixture DB (existing Project/Plan tables), then open that service. Tests
compile the new Host modules using #[path] in the named integration-test files;
production main module declarations are integrator-owned. Add no dependencies
unless a contract gap is reported to the owner first.

One Host lock, one data directory, no second global Plan worker. Startup recovers
running Mission Leader attempts as interrupted, with host_interrupted. Queued
attempts have not launched and may dispatch once on the next run_pending; running
attempts are never replayed automatically. Explicit retry creates one new queued
attempt only from a terminal failed/interrupted attempt with expected_attempt_id.
Keep all previous attempt rows. Repeat retries return current Mission, no new run.
Shutdown must signal/reap harness children before releasing the process lock.

Approval snapshot/counters/unique proposal-to-Mission/attempt dispatch records are
one SQLite transaction. Check successful approval identity before revalidating
moving Git refs. Approval of a new revision revalidates branch tips immediately
before transaction, then rechecks revision inside it. Git is not locked by SQLite:
record validated commits, and future Build approval must revalidate again.
Require completed evidence refs and a completed origin turn. A new proposal card
for the same origin is an idempotent single draft, not one per model retry.

## Joined acceptance (integrator required)

1. Fresh Host has zero Projects/profiles and empty preferences. Global Plan works.
2. Register two local repositories, send scoped Plan message, reopen Client and
   Host; Exploration card opens the same persisted evidence or interrupted state.
3. Picker shows supported defaults without a profile form. Save one combination,
   reopen Host, select it, and confirm one manual preference event despite retry.
4. A real completed Plan turn leads to a validated draft or no draft, never an
   invented approval. Approve a two-Project draft once. Both Project references
   point to one Mission/conversation; first supported Leader turn really executes.
5. Disconnect during approval and retry: same Mission/attempt. Unavailable agent
   preserves Mission with visible failure/retry. Concurrent retries start one run.
6. Moved/deleted branches and stale proposal revisions produce frozen conflicts;
   no Mission/worktree/ref mutation. Default/profile changes never rewrite approved
   Leader configuration. Unsupported agents are not falsely executable.
7. Run workspace Rust checks, both smoke scripts, new service tests, NSH checks and
   all Client tests. Run native flow in light/dark with keyboard controls. Stub
   success alone does not satisfy final joined acceptance or real ACP execution.

Every handoff must return an integration map naming route merges, callbacks,
migration registration, component insertion, network capability paths and shutdown
hooks. Integration is a required fourth stage, not work claimed done by a worker.
