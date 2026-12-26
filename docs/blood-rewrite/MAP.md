# Blood Host port map

Use this inventory to scope porting assignments. Each row identifies behaviors to carry over and the Rust code or contract to compare against. See [PROGRESS.md](PROGRESS.md) for implementation status, verification, and blockers.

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

## Open acceptance checklist

The original Rust route or service is the reference for each item.
Close an item when its supported behavior works over the normal Blood
Host entry point and the named headless check passes. Older progress
entries record their results at the time of the wave.

- [x] Mission and proposal inventory, including pagination and board
  projection. Verify empty and populated Iroh pages and cursor scope.
- [ ] Complete proposal evidence, Git pins and Leader attempt
  provenance with the proposal/approval write contracts. Verify
  collection reads retain all fields accepted by the write contract.
- [x] Worker attempt history, details, blockers and integration
  receipts. Verify real Build history and persisted receipts after
  restarting the Host.
- [x] Worker runtime capability and Pi model inventory. Verify fake
  provider readiness and model projection from disposable config.
- [ ] Match Rust's same-user ownership check for the Pi config file.
  The Blood filesystem metadata currently omits the owner UID.
- [ ] Remaining Mission commands, including proposal revision,
  Explore Report attachment, Leader retry, Specification reference
  and revision routes, Build preview/retry and Verify/Integration/
  Merge repair. Audit state transitions and idempotent replay
  against the Rust routes before scheduling these implementation lanes.
- [ ] Plan and Mission composer permission settings and Code Mode
  approval decisions outside Worker tool dispatch. Verify mode
  persistence, role scope, stale approval refusal and exact replay.
- [ ] Worker chat/handoff and Verify reviewer follow-ups, context
  snapshots and workspace recovery. Audit the Rust command and event
  contracts and distinguish them from existing subscription/lifecycle
  coverage.
- [ ] Production provider adapters, installation/probe, managed
  credentials and native session recovery. Verify fake-provider
  startup and persistence before requiring any external credentials.
- [ ] Skills catalog and live Project skill inventory. Verify public
  list/search and installation with an injected disposable source.
- [ ] Tool capability parity by role. Audit Code Mode discovery,
  Git and workspace tools, Plan evidence and scripts against the
  Rust toolkit registry and verify scoped grants through real sessions.
- [ ] Remaining inherited active Rust Worker states. Verify a Rust
  Work Slice and Worker attempt written before handoff, including
  generation fencing and idempotent Git replay.
- [ ] Headless operational configuration. Audit default data and
  logging paths, environment overrides and packaged startup/shutdown
  diagnostics against the Rust process contract.
- [ ] Direct and HTTPS relay between physical machines. Docker covers
  the isolated network topology locally. Physical-machine verification
  needs a second reachable machine.

The [Host inspection API briefs](briefs/host-visibility/README.md)
cover the first three entries. Release acceptance uses the headless
Host over Iroh. UI is outside this checklist.
