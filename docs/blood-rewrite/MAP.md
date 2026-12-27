# Blood Host port map

This is the Host port checklist. Tick an item after its normal Blood Host entry point passes the listed headless acceptance check. An unchecked item can contain working code. The acceptance check says what still needs proof. [PROGRESS.md](PROGRESS.md) records commits and test results. UI is outside scope.

## Open acceptance checklist

### Current wave before native harnesses

- [x] **Live Worker recovery.** Fake ACP submits advice through Psychoscript, the public Iroh route returns it, and restart preserves it without launching the provider again. Verified in `f72092fe`.
- [ ] **Approval events.** Subscribe over Iroh, see the pending card and its resolution, then reconnect from the saved cursor. Cover allow, deny, interruption, and mode switch without duplicate events. The pending card already works in the conversation snapshot.
- [ ] **Approve for session.** An identical action reuses approval in the same ACP session. A changed action, workspace, session, or permission mode requires a fresh decision.
- [ ] **Graph Build verification checks.** Reject stale snapshots and unsupported multi-Project worktree checks before starting work. Run the approved frozen check in the supported graph flow, including after restart.
- [ ] **Interrupted Assessment recovery.** List eligible and blocked attempts through Workspace recovery. Claim a successor only with proof that the old attempt never received the prompt or ran a tool. Verify exact receipt replay and a single successor launch after restart. The original Assessment launch and startup reconciliation already work.

### Remaining Host parity

#### Mission and Specification

- [ ] **Proposal evidence.** Round-trip the complete Rust proposal evidence through collection and approval, including inherited Explore pins and a concurrent change.
- [ ] **Mission commands.** Verify proposal revision, Specification references and revisions, Build preview/retry, and Verify, Integration, and Merge repair against the Rust routes. For each, check the state transition, stale refusal, and exact request replay. The main delivery path already passes Iroh.
- [ ] **Markdown-only Specification edits.** Preserve captured references and verification checks on a plain save. An explicit empty reference list clears the references. Reject missing evidence without creating a revision or receipt.
- [ ] **Plan and Mission permission settings.** Verify mode persistence, role scope, stale approval refusal, and exact replay through the Host APIs.

#### Recovery and conversation

- [ ] **Worker chat, handoff, and Verify follow-ups.** Compare Rust command and event payloads and context snapshots. Verify delivery, interruption, and reconnect over Iroh.
- [ ] **Workspace recovery across all roles.** Check Onboarding, Captain, Leader, Worker, Verify, subagent, and Assessment. Test exclusion of active attempts, stale permissions or provider identity, and an interruption between successor commit and wake. Mixed-role receipts and request-ID replay already pass.
- [ ] **Inherited active Workers.** Open a Rust-written active Build and verify Work Slice and Worker generation checks, adoption, and a single Git publication on retry. Failed Integration replay and sibling receipt preservation already pass.

#### Toolkit and skills

- [ ] **Workspace read and edit by role.** Add the remaining anchored read, hashline edit, and canonical mutation bindings. Verify selectors with multiple grants, exact patches, anchor relocation, and fallback when patch search limits are exhausted.
- [ ] **Workspace scan and Git evidence.** Compare remaining path rules, defaults, regex limits, and Git argument and response shapes. Verify permitted and foreign projects per role.
- [ ] **Bash workspace boundary.** Verify descriptor-pinned admission, preflight link checks, and the sanitized read-only Git view. Spool retention and restart recovery already have coverage.
- [ ] **Web fetch and CodeDB by role.** Check remaining declarations, grants, and scope refusal. Verify CodeDB scanner ownership and syscall restrictions against the Rust behavior.
- [ ] **Code Mode execution details.** Match role-specific operation and review identity, console and paused-line receipts, and remaining artifact and session supervision behavior. Exercise allow, refuse, interrupt, and replay with fake ACP.
- [ ] **Leader, subagent, and Worker tools.** Compare the remaining live tool bindings with Rust, including Specify background restart and provider-witness resume. Verify observations and receipts through the public Host.
- [ ] **Discovery and grant parity.** For each Rust role, check advertised versus callable tools, namespace and parameter metadata, and refusal outside the grant. Include Restricted Worker and roles with special-case bindings.
- [ ] **Verify evidence budget and grant.** Exhaust the shared 48 KiB budget with real tool calls and verify that calls adding evidence beyond the limit are refused. Compare the optional CodeDB grant and tool-free reviewer behavior against the Rust contract. Pinned evidence, verdict receipts, and enabled skill reads already work.
- [ ] **Live Project skill inventory.** Verify canonical managed install and enablement with an injected source, live Project inventory, and upstream connectivity. Public Catalog list, search, and source detail already pass.

#### Packaged Host

- [ ] **Headless operational parity.** Compare default data and log paths, environment overrides, and packaged startup and shutdown diagnostics. Run against disposable state and confirm restart. Direct Iroh and HTTPS relay-only Iroh already pass on one machine.

#### Native provider harnesses

- [ ] **Pi fresh session and continuation.** Use local fake peers to prove the pinned continuation resumes after the last completed exchange. Only classify a failure as pre-offer when the adapter observed that boundary.
- [ ] **Codex and Antigravity adapters.** Port the production sessions and verify startup, tool exchange, cancellation, and any supported continuation with fake peers.
- [ ] **Managed Vibe lifecycle.** Verify parity for installation, readiness and authentication probes, restricted process setup, and session recovery. Blood already runs the Vibe ACP path with fake peers.
- [ ] **Provider installation and diagnostics.** Check executable discovery, installation, and readiness errors for the supported providers. Verify startup and durable state with fake peers before any live credential checks.

<details>
<summary>Detailed acceptance notes and verified subcases</summary>

Use the [Toolkit parity audit](TOOLKIT-PARITY.md) and its [acceptance evidence](TOOLKIT-PARITY.md#acceptance-evidence-for-follow-up-waves) when taking a toolkit item. The notes below retain previous evidence and references. The checkboxes above carry the current status.

- **Verified at the time:** Mission and proposal inventory, including pagination and board
  projection. Verify empty and populated Iroh pages and cursor scope.
- **Coverage notes:** Verify proposal collection and approval round trips for the full Rust
  evidence payload, including inherited Explore pins and concurrent changes.
- **Verified at the time:** Structured `POST /v1/mission-proposals/{id}/approval` with reviewed pins,
  selected Leader configuration and permission mode. Verify fresh approval,
  persisted Mission detail and replay with fake ACP through Iroh.
- **Verified at the time:** Retry a failed Mission Leader kickoff. Verify attempt fencing, execution,
  stale refusal and durable replay through Iroh with fake ACP.
- **Verified at the time:** Worker attempt history, details, blockers and integration
  receipts. Verify real Build history and persisted receipts after
  restarting the Host.
- **Verified at the time:** Worker runtime capability and Pi model inventory. Verify fake
  provider readiness and model projection from disposable config.
- **Verified at the time:** Match Rust's same-user ownership check for the Pi config file. Verify
  owner mismatch in the metadata policy and valid, writable and symlinked
  profiles through the Iroh model inventory.
- **Verified at the time:** Attach completed Captain Explore Reports to a Mission. Verify scope and
  capacity against Rust HTTP and replay the original attempt over Iroh after
  restart, even when a newer attempt exists.
- **Coverage notes:** Remaining Mission commands, including proposal revision,
  Specification reference
  and revision routes, Build preview/retry and Verify/Integration/
  Merge repair. Audit state transitions and idempotent replay
  against the Rust routes before scheduling these implementation lanes.
- **Verified at the time:** Retry a failed integration inherited directly from a
  Rust-written `wi_current` row. Verify the retry keeps the original
  attempt and Git pins. Preserve other slices, their dependencies and
  integrated receipts when adopting a multi-slice Build, and verify
  exact replay after restarting the Host. Active sibling adoption is
  tracked under inherited Worker states below.
- **Coverage notes:** Inherit captured Specification references and verification-check
  snapshots on a later Markdown-only revision. Verify that a plain
  save preserves the prior evidence and an explicit empty reference
  list clears it through the referenced-revision route. Verify that
  deliverables cannot refer to missing evidence and that snapshot
  errors match Rust without writing a revision or receipt.
- **Verified at the time:** Single-Project Build preview and authorization consume a verification
  check captured from a Blood-native Specify draft. Verify rejects stale
  draft content before authorization and uses frozen bytes after restart.
- **Coverage notes:** Apply the same check rules to the graph Build entry point, including
  Rust's refusal for a worktree check with multiple Projects.
- **Coverage notes:** Plan and Mission composer permission settings and Code Mode
  approval decisions outside Worker tool dispatch. Verify mode
  persistence, role scope, stale approval refusal and exact replay.
  Build Leader takeover verifies live Deny and Approve Once over Iroh.
  The public Mission conversation exposes the pending approval card.
  Approval events and ACP session grants remain open.
- **Coverage notes:** Worker chat/handoff and Verify reviewer follow-ups, context
  snapshots and workspace recovery. Audit the Rust command and event
  contracts and distinguish them from existing subscription/lifecycle
  coverage.
  - **Coverage notes:** Compare discovery and resume decisions for all seven workspace
    recovery scopes: Onboarding, Captain, Leader, Worker, Verify, subagent
    and assessment. Check active-attempt exclusion and the reason returned
    when the original attempt, permission, or provider identity has changed.
  - **Verified at the time:** Register both workspace recovery routes on Iroh. Verify a mixed-role
    request with a durable receipt per target, an identical replay after
    restart, and a conflict for a changed target set under the same ID.
  - **Coverage notes:** For each resumable role, prove the original attempt did not deliver
    its prompt or run tools before reserving a successor. Verify the
    production owner wakes the committed successor once and reconciles it
    after a restart between the receipt commit and the wake.
  - **Coverage notes:** Bind the Assessment owner to the same recovery dispatcher. Port
    the assignment and attempt journal before exposing assessment
    candidates so parent approval, evidence, and selected runtime can
    be rechecked together.
    Startup reconciliation is verified over Iroh for inherited `reserved`
    and `running` attempts, preserving terminal rows and durable evidence.
- **Coverage notes:** Production provider adapters, installation/probe, managed
  credentials and native session recovery. Verify fake-provider
  startup and persistence before requiring any external credentials.
  - **Coverage notes:** Run native Pi session setup with local fake peers, including fresh
    sessions and a pinned local continuation. Verify that the persisted
    session position covers the last completed exchange and that a
    dispatch failure can be classified as pre-offer only when the
    adapter observed that boundary directly.
- **Coverage notes:** Skills catalog and live Project skill inventory. Public Catalog
  list/search and source detail passed Iroh acceptance with disposable
  commands. Verify canonical managed install and enablement with an injected
  source, the live Project inventory, and upstream connectivity.
- **Coverage notes:** Full Toolkit parity. See the [Toolkit parity audit](TOOLKIT-PARITY.md)
  for the Rust-to-Blood comparison of workspace tools, runtime, and roles.
  Use the Rust role declarations and dispatch paths as the inventory.
  Track each tool through discovery, role grant, execution, persisted
  result and restart where applicable.
  The [Rust role matrix](../../apps/host/src/toolkits/codemode/roles.rs)
  distinguishes ten roles. The current [Blood grant matrix](../../apps/host-blood/src/toolkits/codemode/role_grants.blood)
  has Plan, Specify, Worker and Verify. Compare Onboarding and the
  remaining Leader and subagent phases against their real dispatch
  paths, including special-case bindings outside the common matrix.
  - **Coverage notes:** Workspace and evidence tools, including scan, Git, Bash,
    web fetch and CodeDB. Compare available operations and verify
    Project/Worktree scope and permission handling.
    Extend Worker anchored `read` and `hashline_edit` to the other Rust
    write-capable roles. Compare parser normalization, exact diff output,
    and edge cases in anchor relocation and snapshot provenance.
    Extend canonical mutation selectors beyond single-grant Workers and
    verify the remaining Rust role bindings. Worker canonical patch now
    matches the tested repeated-line tie-breaks and keeps localized hunks
    above the former matrix budget. Verify the fallback when the new
    search limits are exhausted.
    Worker scan covers Full Access and Restricted modes, including exact
    registered Project names and foreign-selector refusal over Iroh.
    Live and pinned scans normalize ordinary relative spellings. Restricted
    Worker reads using a normalized spelling passed over Iroh. Compare
    remaining Rust path rules, argument defaults and regex engine
    ceilings. Live and pinned grep share serialized-row budgets and UTF-8
    clipping. Iroh covers verbose comments with case-insensitive matching
    for Worker and Verify, and focused tests cover Unicode and repeats.
    Keep verified Full Access Worker Git evidence. Compare remaining role
    grants and concrete Rust argument and reply differences.
    `web_fetch` has bounded transport and overflow
    publication for Workers, Captain, Specify, active Build Leader and
    Explore, plus Onboarding through its bound ACP request/reply loop.
    Verify refusal passed over Iroh. Leader Done now has a verified
    read-only grant. Its configured web fetch passed over Iroh after
    restart, including discovery, clipped content and overflow readback.
    Compare its remaining Rust declarations separately.
    For Bash, verify descriptor-pinned Worktree admission, link preflight,
    and the sanitized read-only Git view. Capture append failure retains
    the process status and saved prefix, marks the receipt truncated, and
    reports filter failure. Focused stdout read fault tests verify
    interrupted capture and filter receipts, retained prefixed output,
    and replay of the original saved spool after a filter error.
    The writer holds one descriptor and an exclusive spool lease from
    reservation through settlement. Focused tests cover recovery between
    chunks, recovery after close, eviction under contention, and retry
    after settlement publication fails. Settled spool permissions passed
    the live Worker Iroh fixture, and focused recovery tests covered
    interrupted writers, publication retry, and older writable spools.
    CodeDB has a scoped scanner and private index lifecycle. Full Access
    Worker dispatch and candidate-pinned Verify are verified over Iroh.
    Completed Leader CodeDB passed after restart with a pinned snapshot,
    foreign Project refusal, and grant omission when unconfigured.
    Match remaining role bindings and the Rust scanner's syscall restrictions
    and ownership checks.
  - **Coverage notes:** Code Mode approvals, artifacts, assessment and turn
    supervision. Verify allowed, refused, interrupted and replayed
    operations with fake ACP. Wire live approval waiters, session
    consent and durable mode changes. Blood atomically settles script
    receipts, store deltas and final-result overflow. Worker store and
    restart checks pass over Iroh for the integrated flows. Role timeout
    clamps and the enclosing turn budget have focused tests. Match Rust
    operation and review identity, console and paused-line receipts,
    and assessment and subagent bindings. Bash spool startup recovery
    and overflow cleanup for unreceipted publication files passed.
    Worker recovery notice scan, claim and publication have focused
    coverage. Iroh reads an inherited notice parked at startup and refuses
    a foreign attempt. Live Worker recovery launches one Assessment,
    publishes advice, and reopens the ready notice after restart without
    another provider launch. Resuming interrupted Assessments through the
    workspace dispatcher remains open.
  - **Coverage notes:** Leader and subagent tools, Worker observation, activity and
    snapshots. Use the production Rust bindings as the wire reference,
    including `mission.list`, `mission.get`, `orchestration.status`,
    `worker.message`, `worker.list`, `worker.status`, `worker.read`,
    `worker.complete`, and `subagent.run`. Compare the older tool surface
    including `list_missions`, `get_mission`,
    `orchestration_status`, `message_worker`, `manage_work_slice`,
    `message_leader`, `complete_task`, `update_todos`,
    `get_verify_findings`, `propose_repair_slices`, `explore` and
    `delegate_subagent` against the live grants before adding aliases.
    Captain foreground General and Explore and scoped observation are
    wired. Plan Exploration Iroh covers empty scoped inventory, pinned
    child reads, foreign-Project refusal, and child receipt recovery.
    Captain background Explore has durable admission and scheduler
    execution with headless coverage. Captain Explore web fetch and artifact
    readback also pass over Iroh. The Plan-to-Delivery fixture verifies
    Worker completion replay, a single Git witness, and refusal of a
    subsequent tool write. Leader dispatch and generation-fenced takeover
    are wired. A headless Leader turn verifies populated observations,
    takeover of a paused attempt, frozen Git diff, exact replay and
    Integration. The live `slice:<id>` grant pins Worktree identity
    and verifies that a Leader can edit in Full Access before sealing.
    Deny and Approve Once are now verified in `cb3dd48d`. Build Leader background Explore
    and Specify foreground Explore run through the public Host with pinned
    Project grants. Verify Specify background restart and provider-witness
    resume.
  - **Coverage notes:** Existing Blood workspace, scripts and skill-reader tools.
    Compare advertised and callable tools for each role, including
    the Restricted Worker policy, then verify them through normal
    headless sessions.
  - **Coverage notes:** Code Mode tool search and discovery. Worker Workspace schemas and
    active-grant exclusion have headless coverage. Distinct tool names
    mapping to one Psychoscript global have focused regression coverage.
    Build Leader takeover over Iroh verifies the declarations for
    `orchestration.status`, `worker.message`, and `work_slice.manage`.
    Specify over Iroh verifies the Rust `specify.propose` prompt and
    nested argument fields before staging a proposal.
    Captain and Build Leader fake ACP turns verify their distinct Rust
    `subagent.run` summaries and schemas before launching a child.
    Verify remaining namespace and declaration metadata under the actual
    role grants.
  - **Coverage notes:** Verify Code Mode domain tools. Multi-Project Verify exposes
    `verify.commit` and `verify.diff` with pinned target/candidate
    evidence and shares a 48 KiB budget between Git evidence and optional
    CodeDB text. Verify refuses zero-page requests and unsafe evidence,
    checks paths, and filters candidate scan results from `read`, `ls`,
    `find`, and `grep`. Live budget exhaustion coverage remains open.
    Single- and Multi-Project Code Mode require one valid `verify.submit_verdict`
    after successful pinned evidence, and persists the receipt with the
    review. The Toolkit Iroh scenario refuses a text-only verdict.
    Toolkit and Single-Project Iroh confirm that receipts survive restart.
    Both Verify runtimes expose `skill.read` and `skill.list` for the
    enabled catalog. Toolkit Iroh confirms discovery through the grant
    and reading the enabled skill's current revision. Blood still
    exposes optional CodeDB in Verify and accepts text verdicts in the
    tool-free reviewer.
- **Coverage notes:** Remaining inherited active Rust Worker states. Verify a Rust
  Work Slice and Worker attempt written before handoff, including
  generation fencing and idempotent Git replay.
- **Coverage notes:** Headless operational configuration. Audit default data and
  logging paths, environment overrides and packaged startup/shutdown
  diagnostics against the Rust process contract.
- **Verified at the time:** Direct and HTTPS relay-only Iroh on one machine. The Docker fixture
  verified separate Host and client containers, admission, and cursor replay.
  For relay-only coverage, the local HTTPS relay joined two isolated
  networks and both peers verified the fixture CA. This satisfies the
  current transport acceptance scope. See [Host handoff and recovery](PROGRESS.md#host-handoff-and-recovery).

</details>

## Rust references and worker briefs

See [INTERFACES.md](INTERFACES.md) for the shared contracts for the first Project → Plan → agent flow.
The [worker briefs](briefs/README.md) assign files, reference behavior, and verification for that flow.
The [Onboarding wave briefs](briefs/onboarding/README.md) record the first Onboarding assignments.
The [Onboarding interfaces](ONBOARDING-INTERFACES.md) define the shared state and review contracts for those assignments.
The [Mission foundation briefs](briefs/mission-foundation/README.md) scope managed Onboarding and Psychoscript for the next wave.
The [Specify briefs](briefs/specify/README.md) scope Code Mode workspace tools and the first Specify review.
The [Build briefs](briefs/build/README.md) scope approval through the first Worker result.
The [Integration and Verify briefs](briefs/integrate-verify/README.md) scope the first published Mission commit and review.
The [Merge briefs](briefs/merge/README.md) scope the first verified fast-forward and its recovery receipt.
The [combined Merge brief](briefs/combined-merge/README.md) covers re-reviewing a diverged target.
The [multi-Project delivery briefs](briefs/multi-project/README.md) cover parallel slices through Merge and Done.
The [Plan-to-delivery briefs](briefs/plan-to-delivery/README.md) cover the public flow that creates and approves the multi-Project revision.
The [Mission Recovery briefs](briefs/mission-recovery/README.md) cover Worker controls, permission modes, and repair rounds.
The [Worker Permissions briefs](briefs/worker-permissions/README.md) cover one-shot approvals, attempt fencing, and provider capability checks.
The [Restricted Worker briefs](briefs/restricted-worker/README.md) cover confined ACP, exact approval continuation, and Mission permission history.
The [Host Bootstrap briefs](briefs/host-bootstrap/README.md) cover local startup, database adoption, persistent identity, and packaging.
The [Mission Lifecycle Parity briefs](briefs/mission-lifecycle/README.md) cover Resume All, shared delivery, Specify recovery, and Work Slice adjustment.
The [Agent Configuration & Selection briefs](briefs/agent-configuration/README.md) cover discovery, saved profiles and defaults, and effective runtime selection.
The [Global Plan & Exploration briefs](briefs/plan-exploration/README.md) cover durable scope, immutable Git evidence, and cancellation.
The [Project & Mission Workspace briefs](briefs/project-workspace/README.md) cover files, Git views, script discovery, and managed runs.
The [Toolkits & Managed Skills briefs](briefs/toolkits-skills/README.md) cover role grants, scoped script controls, versioned skills, and delivery receipts.
The [Host capabilities briefs](briefs/host-capabilities/README.md) cover skill installation and delivery, activity reconnect, Project Clone, and Iroh peer connectivity.
The [Host Release Candidate briefs](briefs/host-release-candidate/README.md) cover approved skill and toolkit parity, Restricted Worker recovery, Iroh relay, and packaged cutover and restore.
The [Host handoff briefs](briefs/host-handoff/README.md) cover resuming an inherited Build, Restricted workspace mutations, pinned skill files, and HTTPS relay.

The target is a Blood Host with Rust handling Iroh connections and stream I/O through a C ABI. Compare request outcomes, events, and persisted state with the Rust Host over its existing transport.

| Area | What to port or replace | Reference |
| --- | --- | --- |
| Host process | Configuration, startup reporting, shutdown, data-directory ownership, and process recovery | [Startup](../../apps/host/src/main.rs), [configuration](../../apps/host/src/config.rs), [Host data](../architecture/data.md) |
| Transport | Health, request dispatch, error replies, peer authorization, and connection loss. Verify separate client and Host processes, direct connectivity, and relay behavior. | [Host protocol](../architecture/protocol.md), [Iroh probe](../../apps/host-blood/iroh/) |
| Storage | Schema initialization and migration, write transactions, restart recovery, and compatibility with existing Host data | [Database](../../apps/host/src/db/), [Reylo schema](../../apps/host/reylo/schema.sql), [migration tests](../../apps/host/tests/host_db_migrations.rs) |
| Project registry | List, register, resolve checkout identity, deduplicate linked worktrees, preserve registration order, and clone | [Project code](../../apps/host/src/projects/), [registry contract](../architecture/protocol.md#local-project-registry) |
| Project and Mission workspace | Files, Git status and diffs, scripts and managed runs, worktree identity, and checkout recovery | [Project code](../../apps/host/src/projects/), [Mission diffs](../../apps/host/src/missions/diffs/), [workspace tools](../../apps/host/src/toolkits/workspace/) |
| Conversation activity | Snapshots, subscriptions, persisted events, cursor replay, reconnect, and slow-consumer handling over Iroh | [Conversations](../../apps/host/src/conversations/), [Rust stream hub](../../apps/host/src/ws/), [socket tests](../../apps/host/tests/host_ws.rs) |
| Agents and provider harnesses | Discovery, profiles, model and role preferences, process lifecycle, session continuity, and interruption | [Agents](../../apps/host/src/agents/), [harnesses](../../apps/host/src/harnesses/) |
| Global Plan and Exploration | Turn lifecycle, scoped evidence, transcript persistence, cancellation, and recovery | [Plan](../../apps/host/src/plan/), [Global Plan contract](../architecture/protocol.md#global-plan) |
| Project onboarding | Setup conversation, change review, explicit approvals, and completion | [Onboarding](../../apps/host/src/projects/onboarding/), [onboarding contract](../architecture/protocol.md#project-onboarding) |
| Mission lifecycle | Proposal and approval, Specify, Build, Verify, Merge, and lifecycle transitions | [Missions](../../apps/host/src/missions/), [product model](../architecture/product-model.md) |
| Work Slices and Workers | Scheduling, worktree assignment, attempt tracking, handoff, cancellation, and restart recovery | [Work Slices](../../apps/host/src/missions/work_slices/), [workers](../../apps/host/src/workers/), [Host end-to-end test](../../apps/host/tests/work_slice_host_e2e.rs) |
| Code Mode and managed skills | Tool bindings, permissions, approvals, receipts, sandbox execution, and skill installation and delivery | [Toolkits](../../apps/host/src/toolkits/), [skills](../../apps/host/src/skills/) |
| Release and cutover | Build and package the Host with the Iroh adapter and verify headless startup, data migration, and rollback | [Current Nix packaging](../../nix/package.nix), [Blood Host build](../../apps/host-blood/README.md) |

The [Host inspection API briefs](briefs/host-visibility/README.md)
cover the inspection entries. The
[Mission commands and revision evidence briefs](briefs/mission-commands/README.md)
cover proposal revision, Specification references, Build preview and
Worker integration retry. Release acceptance uses the headless Host
over Iroh. Acceptance runs on one machine. UI is outside this checklist.
