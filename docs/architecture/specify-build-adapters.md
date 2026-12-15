# Interactive Specify, worktree preparation, and four runtime adapters

Status: shared contract baseline for three independent Dot implementation tasks.
This adds contracts, not runtime functionality. Current behavior is the committed
first-Leader-turn implementation at ee9fa24. No Worker scheduler, code execution
in worktrees, Verify, merge, remote Runner, or Android belongs in this batch.

The current Host no longer generates checkout-local specification files. See
[Mission specifications](data.md#mission-specifications) for the current layout.

## Outcome and ownership

1. **Specify**: follow-up conversation with durable streamed replies, safe cancel,
   Host-owned context across restarts/runtime switches, immutable Markdown
   specification revisions and explicit approval of the current revision.
2. **Worktrees**: preview current bases, explicit Build approval of an exact approved
   specification, one recoverable managed worktree per participating Project,
   and shared/repository-specific context projection. No setup scripts or Workers.
3. **Adapters**: execute Codex, Pi, Mistral Vibe and Antigravity through one typed
   runtime port, with managed/pinned registry installation, accurate capabilities,
   options/model application, authentication errors, cancellation and process reaping.

| Track | Exclusive writable paths |
| --- | --- |
| Specify | apps/host/src/missions/specify/**; apps/host/tests/specify_service.rs; apps/client/src/domains/mission/specify/**; apps/client/src/domains/mission/specify/__tests__/Specify.test.tsx |
| Worktrees | apps/host/src/missions/build/**; apps/host/tests/builds_service.rs; apps/client/src/domains/mission/build/**; apps/client/src/domains/mission/build/__tests__/Builds.test.tsx |
| Adapters | apps/host/src/harnesses/**; apps/host/src/agents/discovery.rs; apps/host/src/agents/validation.rs; apps/host/tests/harnesses_service.rs; apps/host/tests/agents_service.rs; apps/client/src/domains/agents/**; apps/client/src/domains/agents/__tests__/Agents.test.tsx |
| Integrator | apps/host/src/missions/approval/** and its tests; apps/host/src/missions.rs and apps/host/sql/migrations/004-missions.sql; plan/**; services.rs/main.rs/http.rs; App.tsx, MissionScreen.tsx and other existing mission Client files; nsh.json; root manifests/locks/flake; shared contracts/fixtures/docs |

Every task consumes the shared Rust types, TS declarations, fixtures and runtime
port read-only. Each service is testable with injected callbacks from this
baseline; no task imports another task's implementation. Shared wiring is an
explicit final stage. Build preparation depends on a successful Specify approval
only when the real services are joined, not to begin implementation against fixtures.

## Sources of truth and compatibility

- `crates/protocol/src/specify.rs` and `build.rs`: exact JSON DTOs.
- `crates/protocol/src/mission.rs`: adds the future Build phase. The runtime does
  not emit that phase until the integrated Build authorization is accepted.
- `contracts/{agent-selection,specify,build,installation}.ts`: shared Client structural types.
- `crates/runtime-contract/src/lib.rs`: actual non-wire async RunPort, events and
  cancellation/dispatch errors. This crate deliberately has no provider code.
- `apps/host/sql/migrations/005-delivery-gate.sql`: shared transactional authority between Specify
  approval and Build authorization. It is not a worker-private schema.
- `tests/fixtures/protocol/{specify,build,adapters}/`: common response/input cases.
- `contracts/agents/registry-baseline.json`: snapshot of the four requested ACP
  registry entries, not a floating latest lookup performed at every launch.

All nullable output fields are explicit null. JSON structure alone does not
validate identifiers, authority, bounds, enum/state combinations or scope.
Preserve the existing v1 health/Plan/Project/Agent/Mission routes and response
fields. New Client handling must recognize Mission phase build while old Mission
records still start in specify. No silent data reset or Electron DB import.

## Specify HTTP boundary

All routes are under `/v1/missions/{mission_id}`. JSON and Cache-Control:no-store.

| Method/suffix | Request | Success |
| --- | --- | --- |
| GET /conversation | none | 200 MissionConversation |
| POST /turns | SubmitMissionTurn | 202 MissionTurn; exact replay 200 current same turn |
| POST /turns/cancel | CancelMissionTurn | 200 target MissionTurn; queued cancels immediately, dispatched waits for reaping before terminal publication |
| GET /specification | none | 200 MissionSpecification, current null when absent |
| GET /specification/revisions/{revision} | none | 200 SpecificationRevision |
| PUT /specification | SaveSpecification | 201 new SpecificationRevision; replay 200 exact saved revision |
| POST /specification/approval | ApproveSpecification | 200 exact approved SpecificationRevision |

Initial approval-origin Leader reply appears exactly once in conversation history,
with request_id null, origin approval, stable turn_id equal to conversation_id,
and the original approved objective as user_text. Keep its existing retry/history
records; do not duplicate it on each follow-up or migrate it into a new Mission.

Follow-up identity is (Mission, request_id, exact text, requested selection).
Canonicalize UUID spelling; preserve message text verbatim. Resolve replay before
busy/phase/default checks. The same request_id with changed text, selection or
Mission conflicts. A null selection resolves once from the last accepted
conversation selection, initially Mission.leader_selection. Return and persist the
resolved snapshot; later default/profile edits do not alter it. Replays do not
re-resolve it. Accept at most one active first/follow-up attempt per Mission.
Reject a new message while its first Leader attempt or another turn runs with
409 conversation_busy; do not silently queue it behind unknown work.

Persist accepted input before acknowledging. Commit each assistant chunk before
it is observable. Completed history is the source of context, not provider-local
session files. Replay only the newest contiguous suffix of completed whole
exchanges within 64 KiB; keep all older transcript in SQLite. Failed/cancelled
partial exchanges remain visible but are not supplied as successful context.
Bound current specification/brief/evidence separately. Provider changes A->B->A
must retain the same Host conversation, without duplicate replayed text in the UI.
A fresh provider session with bounded Host context is acceptable in this batch;
native session/load/resume is optional and must not be advertised as implemented
unless tested. Slash commands are ordinary text in this batch, not permission to
run provider-local export, extensions, hooks or filesystem commands.

Cancel is conditional on expected_turn_id. A stale cancel must never kill a newer
turn. New queued work can cancel without spawning; a running invocation receives
the cancellation signal and its process tree is reaped before terminal cancelled
state is committed. Repeat the same cancel operation safely. Cancellation of the legacy approval-origin
turn returns409 turn_conflict in this batch; its existing explicit retry remains
owned by Mission integration. Only follow-up turns use this cancel endpoint. Client disconnect
only stops observation; it never cancels execution. Startup marks dispatched turns
interrupted, retains committed partial text and does not replay them. Undispatched
queued follow-ups retain their durable request and may dispatch once after startup.
Use the RunFailure dispatch evidence for pre-prompt failures; never auto-retry a
prompt known or possibly dispatched.

Error body `{code}`: 400 invalid_request; 404 mission_not_found,
turn_not_found/specification_not_found; 409 request_id_conflict, conversation_busy,
turn_conflict, mission_not_in_specify, revision_exhausted; 413 request_too_large;
422 unknown_agent, agent_unavailable, unsupported_configuration, profile_mismatch,
policy_unsupported; 503 store_unavailable. A stale specification save/approval is
409 SpecificationConflict with code specification_conflict and current state.
All UUIDs are v4 and normalized lowercase. Text <=8 KiB, turn body <=64 KiB.

## Specification authority

Store immutable content/revisions/approval in Host SQLite. Render readable Markdown
copies under `$data/missions/{id}/specification/revisions/{revision}/` using atomic
writes; these are materializations of the durable revision, not a second writable
authority. Reconstruct a missing materialization after restart. External edits do
not silently replace approved content; the UI/editor save route imports intentional
changes. Revisions retain source_turn_id when prepared by a Leader.

Shared Markdown <=48 KiB, each repository appendix <=16 KiB, total serialized
SpecificationContent <=64 KiB, request body <=128 KiB. Require nonblank shared
Markdown; at most eight distinct appendices and only approved Mission members.
Preserve exact bytes/newlines. Canonicalize appendix order by Project ID.

The Leader may produce a draft through a separate validated structured pass after
a completed turn; null means no draft yet. Structured draft schema is exactly
SpecificationContent|null, not arbitrary prose extraction. It uses the same
selected runtime and policy; an artifact failure never erases the successful
conversation reply. Capture expected_revision before starting that turn/pass and
CAS on save: a concurrent user edit wins; report a stale candidate rather than
overwrite it. A successful artifact never approves itself. Its automatic result
must fit the adapter's 32 KiB reply bound; manual editor saves may use the full
content budget. Avoid infinite repair/retry passes when output is invalid.

expected_revision=0 creates revision1. New saves increment once, check overflow,
record operation identities and return the immutable saved revision on replay.
Approval requires the exact current revision; it records that revision independently
of future draft edits. Saving a newer draft preserves the old approval as outdated.
Build requires latest revision == approved revision. Replayed old approval returns
its original proof, never approves a newer revision. History endpoint keeps every
revision accessible. Show an explicit stale/conflict state in the editor.

## Shared delivery gate and race rules

Apply `apps/host/sql/migrations/005-delivery-gate.sql` at schema4->5. Specify schema is5->6; Builds
schema is6->7. Worker SQL lives at apps/host/sql/migrations/006-specify.sql and
apps/host/sql/migrations/007-build.sql. Only the integrator changes user_version, under the existing Host
process lock. Both services require schemas already applied; their test databases
apply the shared gate plus owned schema and a minimal Mission fixture.

Specify creates a gate row on first save, owns spec_revision/approved_revision,
and updates it in the same transaction as revision/approval writes. Builds alone
sets build_id in its authorization transaction. Both use immediate transactions.
A new spec save/approval or follow-up turn is refused after build_id is set;
Build must condition its gate update on exactly the reviewed approved/current
revision and build_id IS NULL. This prevents a simultaneous editor/approval/Build
race from authorizing an obsolete spec. Model, filesystem and Git calls happen
outside SQLite transactions; recheck gate state inside before committing.

Gate row lifecycle belongs to the Mission; no worker deletes it or clears build_id
as an error-recovery shortcut. Revising after Build starts needs a future explicit
return-to-Specify flow. Failed preparation retains its Build authorization and
retries the same pinned specification/commits. No new spec approval is implied.

## Build preview/authorization and worktrees

| Method/suffix under /v1/missions/{id} | Request | Success |
| --- | --- | --- |
| GET /build-preview | none | 200 BuildPreview |
| POST /build | ApproveBuild | 202 BuildPreparation; exact replay 200 same Build |
| GET /build | none | 200 BuildPreparation, or 404 build_not_found |
| POST /build/retry | RetryBuildPreparation | 202 same Build preparation; replay 200 |

Preview requires a current approved spec and resolves current tips of the Mission's
existing approved base branches. It does not mutate the original Mission approval.
The UI displays these fresh tips and exact specification revision before approval.
POST revalidates identity, complete sorted Project scope, branch names and expected
tips immediately before the authorization transaction, then rechecks the shared
gate inside. A changed tip is 409 BuildConflict/base_changed with new preview;
no worktrees or approval are created. Unavailable/deleted refs return 422
base_unavailable and require correction rather than substitution. Once accepted,
retries use pinned commits even if upstream branches move afterward.

One Build authorization per Mission in this foundation. Persist authorization,
Project ledger rows and gate.build_id atomically; acknowledge only after commit.
The process worker creates Git worktrees afterward. Do not hold a DB transaction
across Git or filesystem IO. Invalid/repeated requests must not execute Git writes.
Fresh approval changes the projected Mission phase to build; UI says worktree
preparation, not that Workers are implementing code.

Managed root: `$data/missions/{mission_id}/worktrees/{project_id}`.
Managed branch: `sakti/m/{mission_id}/{project_id}`. IDs are Host-validated UUIDs,
never titles, arbitrary paths or model-supplied branch fragments. Validate registered
root/common-directory identity with existing Project plumbing. Use pinned commits,
argument arrays, bounded read/write output, timeouts and cancellation/process reaping.
Never stash/reset/clean the user's original checkout. Dirty source checkouts are
allowed because worktrees start from committed snapshots; local changes stay put.

Record creating intent before Git mutation. On crash/retry inspect actual Git
registration, canonical path, branch, common directory and owned ledger, then
reconcile the same operation. Pre-existing foreign paths/branches are conflicts,
not adoption candidates. Never delete/recreate a directory merely because it has
the expected name. Dirty or unexpectedly advanced managed worktrees become
needs_attention, are retained, and require intervention. Keep ready repositories
when another fails. Retry prepares remaining members without duplicating ready
ones. No force remove, blanket prune, branch overwrite or automatic orphan sweeper.
Shutdown bounds/reaps Git children; leftover ambiguous locks/state are surfaced,
not removed blindly. Ready means all members exist with verified ownership and
spec projections, not that tests or code implementation have passed.

Project context projection: `.agents/missions/{mission_id}/SPEC.md` contains the
shared Markdown, `PROJECT.md` only that repository's appendix (or explicit no
appendix), and `manifest.json` pins Mission/Project/spec revision/Build identity.
Refuse symlink components/collisions, write atomically within the owned worktree,
and never overwrite tracked user content at those paths. Exclude this exact
generated directory using the repository's Git-resolved info/exclude, preserving
its existing bytes and checking its safe common-directory location. Do not stage
or commit generated context. A projection failure leaves the worktree recoverable.
Do not run .agents/sakti.json worktreeSetup, package installs, hooks, nix/direnv
trust activation, or arbitrary repository commands in this foundation; explicit
setup execution is deferred and must be named as a deliberate difference from old.

Errors `{code}`: 400 invalid_request; 404 mission_not_found/build_not_found;
409 request_id_conflict, build_in_progress, build_approval_conflict,
worktree_conflict, revision_exhausted; 413 request_too_large; 422
specification_not_approved, project_unavailable, base_unavailable;503 store_unavailable.
A stale spec uses 409 SpecificationConflict; changed bases use BuildConflict.
POST/retry bodies <=64 KiB; scope1..8 exact members, full local refs/commit IDs.
In-progress replay returns current progress, never blocks until all Git operations
finish. Retry needs expected_build_id and is allowed only failed/interrupted.

## Runtime port and adapter authority

Use `sakti_runtime_contract::RunPort` directly. Every caller supplies its immutable
selection and Host-owned cwd/data_dir/history/instructions/prompt. All four current
purposes are read-only/no-tools; worktree creation is NOT a grant to run a Build
agent with writes. Abort before dispatch with PolicyUnsupported if restrictions
cannot be enforced by that provider. Declining ACP permission requests alone is
insufficient for a provider executing its own tools without delegation.

Serialize frames as JSON-RPC, accept partial IO/CRLF, bound frames to1MiB, assistant
reply to32KiB, instructions to128KiB, history whole exchanges to64KiB, prompt8KiB
(or a structured-purpose prompt budget of32KiB), total serialized input256KiB.
Ignore reasoning/diagnostics as assistant text; normalize actual assistant events.
Separate initialization/session readiness from authentication and model selection.
Use initialize capabilities and session config/model methods; re-read effective
values and reject silently ignored model/options. Do not claim support based on
finding an executable alone. Unsupported platform/configuration is visible.

RunPort emits TextDelta through a bounded channel and returns exactly one result.
Consumer persists chunks while concurrently awaiting runtime completion, drains
remaining events before terminal commit, and checks totals as a defense in depth.
The producer releases all sender clones and reaps all spawned descendants before
return. stop=true means cancellation/shutdown, not dropping the Client stream.
Safe setup retries are bounded and only before confirmed/possible prompt dispatch.
After dispatch, never retry automatically. Runtime-native history is optional;
Host state remains authoritative across sessions/hosts/runtime switching.

Stable Agent IDs remain codex, pi, mistral-vibe, antigravity. Registry IDs are
codex-acp, pi-acp, mistral-vibe, antigravity-acp respectively. Do not normalize
unknown IDs into another provider. Preserve legacy mistral-vibe identity, managed
Vibe location/profile and SAKTI_VIBE_ACP_BIN test override.

Registry snapshot comes from the primary ACP registry. Use pinned manifest args,
versions and checksums for managed installs; do not hardcode old agy flags onto a
new Antigravity distribution. Resolve configured absolute override, valid managed
installation, then trusted host installation/bridge candidates, documenting any
intentional ordering change from old. No shell command strings from settings.
Preflight candidate compatibility; skip broken/blocked candidates with sanitized
reasons rather than run the first path blindly. Never silently fall back to Vibe.
Keep installation, compatibility and auth as separate states.

Installation is an explicit action, not startup/catalog side effect. Provide
POST /v1/agents/{id}/installation with {request_id,expected_version}, returning202
AgentInstallation (replay200), and GET same path returning200 current status.
POST /v1/agents/{id}/probe returns200 AgentProbe without a model prompt or automatic
browser/login. User auth remains user-controlled; expose a sanitized sign-in hint.
No secrets or raw stderr in JSON/logs. Concurrent install/replay is per-agent
serialized and survives interrupted attempts. A failed update preserves the last
working installation, activates a new one only after successful extraction and
preflight, and records distribution/package integrity in its manifest.

Use the archived installer tests for offline cache, corrupt checksums, unsafe
archive entries (absolute/.. paths, symlinks/hardlinks/device nodes), interrupted
install, per-platform distributions, managed uv and missing dependencies. Vibe
keeps the existing managed uv environment workflow; Codex/Pi use pinned ACP bridges
and managed package prefixes rather than bare npx latest at every launch. Pi also
needs a compatible native Pi executable/provider configuration; bridge installation
alone is not readiness. Antigravity needs its tested keyring environment scrubbing.
Do not bundle or silently obtain provider credentials. Host dependencies already
include reqwest (rustls), sha2, flate2, tar, zip and libc for bounded downloads,
integrity, archive validation and process containment. Use these and the existing
Tokio/Rusqlite/Serde stack without manifest/flake/lock edits. Additional dependency
needs are contract gaps to report before relying on them, not private root edits.

Installation/probe error bodies are `{code}`: 400 invalid_request; 404
unknown_agent; 409 request_id_conflict, installation_in_progress,
registry_version_conflict; 413 request_too_large; 422 unsupported_platform,
invalid_configuration; 503 store_unavailable. Bodies <=8 KiB. Probe has no body.
An accepted install that fails asynchronously returns AgentInstallation with
state failed and its typed error_code; an unavailable/auth/policy probe outcome
is a successful 200 AgentProbe, not a transport error. Catalog reads never install
or spawn a model prompt.

## Concrete independent service seams

Each new Host module exposes `pub(crate) fn open(data_dir:&Path,ports:Ports)->Result<Service,String>`
and `pub(crate) fn router(service:Service)->axum::Router`. Both state services are
Clone. Error strings at callbacks are the exact documented sanitized error codes.
Use owned arguments and `PortFuture<T>=Pin<Box<dyn Future<Output=Result<T,String>>+Send>>`.
These typedefs may be local per service, not a new runtime in crates/protocol.

Specify module service is `Specify`; `Ports` fields:
- mission: Arc<dyn Fn(String)->PortFuture<Mission> +Send+Sync>
- validate_agent: Arc<dyn Fn(AgentSelection)->PortFuture<AgentSelection> +Send+Sync>
- run: sakti_runtime_contract::RunPort
- build_preparation: Arc<dyn Fn(String)->PortFuture<Option<BuildPreparation>> +Send+Sync>
Expose async `run_pending(&self,stop:watch::Receiver<bool>)->Result<(),String>` and
`approved_revision(&self,mission_id:String,revision:u32)->Result<Option<SpecificationRevision>,String>`.
`build_preparation` is a read-only UI/state hint; the transaction gate is the authority.

Builds module service is `Builds`; `Ports` fields:
- mission: Arc<dyn Fn(String)->PortFuture<Mission> +Send+Sync>
- approved_spec: Arc<dyn Fn(String,u32)->PortFuture<Option<SpecificationRevision>> +Send+Sync>
- project_location: Arc<dyn Fn(String)->PortFuture<PathBuf> +Send+Sync>
Expose async `run_pending(&self,stop:watch::Receiver<bool>)->Result<(),String>` and
`current(&self,mission_id:String)->Result<Option<BuildPreparation>,String>`.
Callbacks resolve private paths through registered identity validation, not user DTOs.

Adapters module service is `Harnesses`; `pub(crate) fn open(data_dir:&Path)->Result<Harnesses,String>`,
`pub(crate) fn router(service:Harnesses)->axum::Router`, async `catalog(&self)->Result<AgentCatalog,String>`,
`run_port(&self)->sakti_runtime_contract::RunPort`, and async
`shutdown(&self)->Result<(),String>` for outstanding install/probe processes.
Wire existing Agents discovery through this source only after integration; avoid
second conflicting catalogs. Its new tests compile both modules as needed.

Client Specify exports `SpecifyPanel(props:{missionId:string; readOnly:boolean}):JSX.Element`
in apps/client/src/domains/mission/specify/SpecifyPanel.tsx. It owns chat/editor/spec approval UI.
Client Builds exports `BuildPanel(props:{missionId:string}):JSX.Element` in
apps/client/src/domains/mission/build/BuildPanel.tsx. It owns preview/Build approval/progress/retry UI.
Each builds against frozen fixtures, no missing-sibling imports. Adapters owns
existing Agents UI/API for install/probe/auth presentation. The integrator inserts
both panels into current MissionScreen, adds network capabilities, phase projection,
module declarations and callbacks, and preserves Plan draft/navigation.

## Archived behavior/regression mapping

Reference old worktree b9c0b0d (full commit in snapshot manifest). The zipped
reference/old/ slice is read-only source/test evidence, not runtime code to execute
or an instruction to restore Electron dependencies.

- harness-dialects.test.ts: declarative Vibe/Antigravity differences, vendor tool
  normalization, lost/poisoned sessions, sign-in error, keyring env, candidate
  ordering, real initialize preflight, permission bypass only under authorized
  full access. This batch has no full-access mode: bypass must never appear.
- acp-session-setup.test.ts: capability absence, load/resume fallback, replay-idle
  readiness and late config options. Native restore is optional; mapping must state
  which cases are ported and which are replaced by bounded Host transcript replay.
- acp-resilience.e2e.test.ts: killed process, hung initialize/load/prompt, detached
  children holding pipes, dispatched-vs-undispatched crash recovery, failure before
  prompt and context retained across A->B->A. Prioritize deterministic fake peers
  and real child process tests, not live provider credentials in CI.
- harness-installer.test.ts: registry distributions, offline cache, integrity,
  safe extraction and atomic managed installation/uv. Pin four requested IDs.
- worktree-manager.ts/git.ts: mission branch/path allocation and exact error
  categories. New UUID/ledger roots intentionally replace old mutable title slugs.
- worktree-setup.test.ts: config/lockfile setup selection, timeout with grandchildren,
  spawn failures and output tail. Setup execution is deferred; do not accidentally
  port automatic shell execution. Process-tree timeout lessons apply to Git/adapters.
- worktree-sweeper.test.ts: live/parked/dirty/fresh trees retained, idempotent recovery.
  This foundation has no automatic deletion; retain these protection cases rather
  than porting an autonomous cleanup policy.

Each Dot result must include PORTING.md mapping relevant archived case names to
new tests or explicit deferred differences. Do not claim a whole old suite was
ported by copying filenames. Include credential-free malformed/oversized/partial
frame fixtures and per-provider initialize/model/options/cancel/auth scenarios.

## Required joined acceptance

1. Start with current schema4 data; keep existing Plan, Explorations, profiles,
   approvals and initial Leader history. Migrate once through7; reject unknown versions.
2. Send a Specify follow-up, close/reopen Client mid-turn, restart Host after chunks
   committed, retain partial/interrupted state and every completed exchange. Switch
   Codex->Pi->Codex with no duplicate assistant output or missing Host context.
3. Draft a specification, make concurrent user/Leader edits, reject stale writes,
   approve an exact current revision and keep it readable after restart.
4. Preview two repository bases, simulate movement before Build approval, get a
   reviewable conflict with no directories. Approve refreshed bases/spec once;
   duplicate concurrent requests produce one Build and one worktree per Project.
5. Kill Host after first Git worktree creation but before all ledger/projection
   writes. Restart/retry reconciles safely, preserves the first tree and any edits,
   finishes the other, and projects only relevant instructions without tracked diffs.
6. Four adapters run controlled protocol peers for text/options/auth/cancel/limits;
   actual provider smoke is separate and credential-dependent. Pi must not claim
   policy enforcement merely from ACP permission denial. Reap child trees on cancel.
7. Build ready never launches Workers/setup commands. Native Client permits chat,
   spec approval, preview, worktree progress/recovery and Back in light/dark via keyboard.

Only after the three results are joined do integrated tests establish end-to-end
behavior. Mock acceptance is each worker's local boundary test, not final assembly.


## Independent test and integration procedure

Standalone Rust tests include the owned module with `#[path]` (for example,
`#[path = "../src/missions/specify/mod.rs"]`).
They must not need a new `mod` in main.rs or an unreturned sibling patch to compile.
Declare their minimal Mission fixture and callback stubs locally, apply the shared
gate and owned schema directly, and exercise the real module router on an ephemeral
loopback listener. Database location is the existing `$data/host.sqlite3`; never
create a second database to simulate cross-service atomicity.

Each Client task owns a testing/FixtureApp.tsx under its own namespace with a
fake transport using the frozen payloads. Reuse existing UI components/theme and
read NSH/design skills; add any proposed shared DESIGN.md motion inventory text
to the task's HANDOFF.md for the integrator, rather than editing that shared file.
Target desktop Linux now, with light/dark and reduced-motion checks. Native
verification after joining uses the existing NSH native test mechanism; Python
is a packaging tool, not an alternative Client E2E framework.

Integrate adapters, then Specify, then Builds. During integration, apply schema
steps4->7 once under the existing Host lock; connect run ports to Plan, preparation,
initial Leader and follow-ups; map normalized errors; merge routes; replace the
single-provider discovery; gate legacy retry/phase projection; and insert panels.
Add joined acceptance tests plus native light/dark flows. The three separate
worker suites establish only their own boundaries. They cannot establish real
cross-service wiring, legacy migration or the delivery gate race until assembled.
