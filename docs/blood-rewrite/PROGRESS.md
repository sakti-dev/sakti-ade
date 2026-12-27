# Blood Host rewrite progress

See [MAP.md](MAP.md) for the inventory of Host capabilities to port.
For Toolkit follow-ups, start with the
[acceptance evidence](TOOLKIT-PARITY.md#acceptance-evidence-for-follow-up-waves).
It links verified operations to their fixtures and names the remaining
cases. Older entries below preserve the results of each wave.

## Current priority

- Specify activity now journals pending and resolved Build Leader approval
  events in the same transactions as the approval receipts. The package
  check, 39 focused tests, and shared library build passed. Leader
  takeover over Iroh read both pending and resolved events in order for
  Deny and Approve Once, exactly once per decision. Session-grant identity
  propagation remains open.

- Onboarding Code Mode reads the active managed draft through `read`,
  `ls`, `find`, and `grep`. The package check, nine Onboarding storage
  tests, shared library build, and Onboarding Iroh scenario passed. The
  fake ACP turn checked raw and anchored reads of draft-only content,
  listing, finding, grep, and rejection of a foreign Project.

- Assessment workspace recovery now checks the current Worker or Merge
  owner, pinned Pi witness, and private session directory through the
  public recovery dispatcher. The package check and 13 focused tests
  passed, including blocked receipts and replay. The rebuilt library
  passed the mixed-role Rust HTTP/Blood Iroh recovery regression.
  Native Pi Assessment continuation remains open and returns a blocked
  receipt without reserving a successor.

- Toolkit Iroh verifies the 48 KiB Verify evidence budget across separate
  scripts in one review turn. Pinned diffs consume the shared budget, a
  further large diff is refused, and a smaller diff still succeeds. The
  fake ACP fixture runs this case without a CodeDB scanner.

- Worker recovery has a standalone scheduler that starts after
  startup recovery and signals the Assessment cancellation service before
  joining the background thread. The package check, 55 focused dispatch
  and Assessment tests, Forge probe build, and both Legacy Integration
  Retry Iroh cases passed. The live Worker recovery fixture uses fake ACP
  and Psychoscript to publish advice from a frozen prompt in a private
  cwd. The public route returns the same ready advice after restart.
  The fixture verifies that the provider launched once. Workspace
  recovery of an interrupted Assessment remains open.

- Verify Code Mode exposes `skill.read` and `skill.list` behind the
  active review fence. The reader supports the enabled managed and local
  catalogs and checks file access and enablement around reads. The package
  check, eight focused reader and discovery tests, shared library build,
  and Toolkit Iroh with fake ACP passed. Iroh listed the enabled fixture
  skill and read its current revision while Workers used their pinned
  revision. Skill reads leave the verdict evidence prerequisite intact.

- The Mission conversation now exposes the Build Leader's pending Code
  Mode approval for the exact active turn. The lookup supports Blood's
  Mission-keyed scripts and inherited Rust conversation IDs. The package
  check, 22 focused tests, and shared library build passed. Leader
  takeover over Iroh reads approval IDs from the public conversation,
  submits Deny and Approve Once, and confirms the pending card is absent
  after completion. Approval events and session grants remain open.

- Single-Project Verify with Code Mode now uses the shared evidence filter,
  checks its own durable review and Git pins, and requires a submitted
  verdict. The Reylo migration adds an optional receipt and keeps the
  existing verdict projection for phase and repair logic. The 29 focused
  tests passed, including legacy rows and reset paths. The storage guard's
  four receipt tests passed after adding refusal of mismatched verdicts.
  Single-Project Iroh verifies the evidence prerequisite, duplicate
  refusal, pinned checks, and receipt replay after restart. Multi-Project
  Toolkit Iroh passed on the same library build.

- Worker recovery notice publication revalidates the exact claim and only
  stores canonical advice. The Iroh recovery read returns the saved state
  and advice without mutating the notice. The package check, 16 focused
  notice and advice tests, and library build passed. Both Legacy Integration
  Retry Iroh cases read the startup-parked Rust notice, refuse a foreign
  attempt, and read the same response after restart. Live advisory launch
  and Assessment scheduler integration remain open.

- Build Leader live Code Mode writes now bind approval to the durable
  script, exact action and pinned Worktree. The decision route revalidates
  the lease and applies mode switches transactionally. The package check,
  library build, and 28 authority, admission, wire and Worker dispatch
  tests passed. Fake ACP Leader takeover over Iroh verifies Deny and
  Approve Once before checkpointing and integrating the approved change.
  The fixture reads the pending approval ID from disposable SQLite.
  Public approval card delivery and ACP session grants remain open.

- Multi-Project Verify applies the Rust core evidence filter to candidate
  `read`, `ls`, `find`, `grep`, and optional CodeDB replies before returning
  them to the script. Successful pinned evidence unlocks
  `verify.submit_verdict`. The per-turn 48 KiB budget covers CodeDB text
  and pinned Git evidence. The package check, six core and Git evidence
  tests, library build, and fake ACP Toolkit Iroh with and without the
  Nix-pinned CodeDB scanner passed.
  Iroh refuses a zero-page `ls`, keeps the verdict locked after that
  refusal, and then accepts it after a pinned `read` before any Git evidence.
  Single-Project dispatch and live budget exhaustion remain open.
- Worker recovery notice scan, claim and parking passed the package check
  and all seven focused tests. Host startup now parks abandoned dispatches.
  The shared library build and both Legacy Integration Retry Iroh
  scenarios passed, checking the abandoned notice and the original Git
  publication and replay. Scheduler wiring and provider launch remain open.

- Multi-Project Verify with Code Mode now requires one valid verdict
  receipt after pinned Git evidence. The existing review write persists
  the full receipt, including the summary and scoped finding evidence.
  Sixteen focused tests, the package check and the library build passed.
  The Toolkit Iroh fixture rejects text-only output, requires evidence,
  refuses a duplicate, and reopens the original receipt after restart.
  Leader takeover passed with a Code Mode verdict. Lifecycle passed after
  its editor fixture adopted the canonical save request. It checks the
  saved finding, the fresh passing receipt after repair, and Merge.
  Legacy text reviews, Single-Project Verify and other evidence tool
  prerequisites remain open.

- Multi-Project Verify now discovers and calls `verify.commit` and
  `verify.diff` against the reviewed target and candidate. A shared
  48 KiB budget covers these two Git tools for the reviewer turn. The
  package check, two pinned evidence tests, library build and fake ACP
  `plan_to_delivery.py --toolkits` passed. The Iroh scenario checks the
  live schemas, matching candidate OIDs, the expected patch, and foreign
  Project refusal. Single-Project wiring, budget exhaustion coverage,
  receipt enforcement and Verify skills are still open.

- Captain and Build Leader discovery now return their Rust `subagent.run`
  summaries and schemas. The durable script scope selects the declaration,
  and the active grant still filters visibility. The isolated package
  check, eight declaration tests, library build, `plan_exploration.py`
  and `plan_to_delivery.py --leader-takeover` passed over Iroh with fake
  ACP. Onboarding declaration parity remains open.

- Bash stdout read faults after a captured prefix now have focused
  coverage for both saved commands and filters. The receipt reports
  interruption and truncation with no exit code. The saved command
  retains the prefix and a filter fault leaves its original spool
  readable. The package check, all 15 capture/spool tests, library build
  and the fake ACP `plan_to_delivery.py --toolkits` Iroh regression passed.
  The read fault is injected in the focused tests. Rust's separate
  cleanup-unproven result remains open.

- Specify Code Mode discovery returns the Rust `specify.propose` prompt
  and nested argument schema under the active grant. Focused tests verify
  the complete schema and prompt, search, and omission outside the grant.
  The package check, all four Specify and Leader declaration tests, and
  the library build passed. `plan_to_delivery.py --toolkits` passed over
  Iroh with fake ACP, checking the declaration before staging a real
  specification revision. Namespace and inline metadata parity remain
  separate checks.

- Bash capture keeps the spool descriptor and exclusive lease through
  settlement. Recovery skips a live writer and reconciles the committed
  prefix after close. A settlement failure leaves the sealed spool
  available for explicit retry without replacing the original process
  outcome with an interrupted receipt. Direct stdout read failure coverage
  stays open.
- Build Leader discovery exposes the schema and summary for
  `orchestration.status`, `worker.message`, and `work_slice.manage`
  under the live grant. Other role declarations remain open.
- The isolated package check, 15 focused tests, and shared library build
  passed for both changes. The disposable fake ACP Iroh fixtures
  `plan_to_delivery.py --toolkits` and `--leader-takeover` passed on
  the final build. The initial Toolkit run stopped on a completed Leader
  turn with `store_unavailable` after exercising the Bash spool.

- Workspace scans normalize dot components and repeated or trailing
  separators in granted relative paths. Parent traversal, `.git` and
  absolute paths remain refused. The isolated package check, build, and
  all 24 scan and permission tests passed. Iroh `--restricted-single`
  verified a named Project read using `./README.md/` through the Restricted
  admission path and passed the existing crash and consent scenarios.

- Completed Leader CodeDB queries the saved Project snapshot. The package
  check, six focused Leader tests and library build passed. Iroh
  `plan_to_delivery.py --toolkits` passed with and without the pinned
  scanner. The completed Leader found its Project symbol, refused a
  foreign Project, and lacked the grant when the scanner was unset.
  An initial run used an unsupported profile symlink and another stopped
  on an intermittent Worker skill read before reaching Leader Done.

- Bash capture append failure preserves the saved prefix and process exit
  code. Settlement persists truncation, and a completed filter with failed
  capture reports a failed pipe. Three focused cases, the package check,
  build and `plan_to_delivery.py --toolkits` all passed in the isolated
  snapshot. The focused run injects an append failure through SQLite.
  Direct stdout read-error coverage and run-long writer locking stay open.

- Workspace grep shares exact serialized-row budgets between live and
  pinned scans. Fourteen focused grep/scan tests cover contextual budgets,
  UTF-8 clipping, Unicode, repeats and Rust-incompatible syntax. The
  isolated package check, library build and `plan_to_delivery.py --toolkits`
  passed. Fake ACP verified the trailing verbose comment with ignore-case
  in both Worker and Verify after correcting the fixture's regex. Engine
  ceilings and other scan path/default differences remain open.

- Bash spool settlement seals the pinned descriptor to owner-read `0400`.
  The isolated package check, all eight `bash_output_tests.blood` cases,
  library build, and `plan_to_delivery.py --toolkits` passed. The live
  fixture verifies `0400`, replay in the owning attempt, and refusal from
  another attempt. Focused tests cover interrupted recovery, legacy spool
  sealing, and retry after receipt publication fails. Capture-failure
  status and a run-long writer lock remain open.

- Toolkit and Code Mode are the next acceptance targets. Work on native
  Pi is paused after the JSONL framing starter. Native providers are
  scheduled for the last implementation wave.
- Pi runtime identity and witness validation, plus the Vibe ACP adapter,
  live under `src/harnesses/providers/` with their focused tests. The
  common agent catalog, selection and adapter contracts live under
  `src/agents/`.
- Discovery validates the final granted catalog, including synthesized
  declarations. All five focused discovery tests passed, including the
  regression for distinct tool names that map to one JavaScript global.
- Canonical patch now uses Myers with compact cleanup and replacement
  ordering. All 16 focused patch and discovery tests passed. The rebuilt
  Blood Host passed `plan_to_delivery.py --toolkits` over Iroh with fake
  ACP, including the exact repeated-line diff for a move. The 2,200-line
  fixture preserves two localized hunks above the former matrix budget.
  Inputs beyond the new search limits use a bounded replacement fallback.
- The shared web runtime keeps Captain, Leader and Explore overflow under
  the owning conversation, turn and script. The package check, four focused
  web runtime tests, and three disposable Iroh scenarios passed: Plan
  Exploration, Plan-to-Delivery Toolkit, and Leader takeover. Verify
  refused web fetch. Onboarding now exposes review, skill read and
  configured web fetch over its bound ACP loop. All 22 focused tests and
  `projects_parity.py --onboarding` passed over Iroh with fake ACP. The
  fixture refused a stale binding, read the turn-owned overflow after
  restart, confirmed and applied the managed review, and exercised the
  legacy helper timeout and process cleanup.
- Assessment submission now has a transaction boundary for the active
  attempt and a role-local result dispatcher. The focused storage fixture
  checks rejection of stale parent authority, foreign turns, invalid
  payloads and duplicate submissions. Production Worker and Merge owner
  bindings, launch and settlement remain open.
- The latest discovery and Git evidence changes passed all ten tests
  in `discovery_tests.blood` and `git_evidence_tests.blood`.
  Discovery now supplies Rust's default description and signature guide
  for undeclared role namespaces. Git evidence derives attributes from
  HEAD for live reads and from the pinned commit for pinned log/show.
  The new Git fixture checks an uncommitted binary attribute and a later
  HEAD that differs from the reviewed commit. The rebuilt library passed
  `plan_to_delivery.py --toolkits` over Iroh with fake ACP, including
  the live Worker's `script.manage` search and default namespace metadata.
- Overflow artifact reconciliation runs at Iroh startup under the artifact
  receipt writer lock. All five focused reconciliation tests passed,
  including a rolled-back publication and a contended live writer.
  The Forge probe build, Blood package check and library build passed.
  `toolkit_artifacts.py` verified removal of an unreceipted final file and
  a staging file before Iroh serves requests. It also verified that a
  committed receipt remains readable after restart and that unrelated
  files and symlink targets are preserved.
- Completed Mission Leader admission recognizes both lifecycle Done and a
  landed Blood multi-Project merge receipt for the current Build revision.
  The read-only grant uses the saved Build tree instead of provisioning a
  Specify draft. The package check, 12 focused Leader and Assessment tests,
  and rebuilt `plan_to_delivery.py --toolkits` passed. The headless fake
  ACP turn after merge and restart read delivered `RESULT.md`, listed
  Workers, rejected write, takeover and subagent tools, and left HEAD
  unchanged. Canonical scan and remaining Rust Lead Done declarations
  stay open.

## Landed in `11809f28`

- Pinned Blood 0.0.23 in the [Nix flake](../../flake.nix). Organized Blood source under `src/`, module tests under the module's `__test__/`, and cross-module tests under `tests/`.
- Proved the Iroh-to-Blood call path over loopback. The [Rust probe](../../apps/host-blood/iroh/src/main.rs) handles streams, and the [Blood dispatcher](../../apps/host-blood/src/transport/iroh.blood) generates replies. Removed the early HTTP and WebSocket prototypes from the Blood Host.
- Ported Project list and register to the [Blood Project domain](../../apps/host-blood/src/projects/). The [parity harness](../../apps/host-blood/tests/projects_parity.py) compares status and body against Rust Host HTTP. It covers invalid paths, linked-worktree deduplication, independent clones, insertion order, and persistence after reopen.
- Verified 26 Blood tests, zero lint findings, the shared library build, the locked Forge build, Iroh smoke, and Project parity. The [Blood Host README](../../apps/host-blood/README.md) records the verification commands.

## Open constraints

- The local Iroh Host has a persisted identity. Peer admission and direct
  and HTTPS relay connectivity passed over isolated Docker networks.
  Physical-machine verification remains open.
- Blood and Rust share Reylo migrations, including the
  [guarded Worker permission trigger](SQLITE.md). Packaged verification
  covers fresh bootstrap, Rust Project adoption and supported active
  Build cutover. See the [open checklist](MAP.md#open-acceptance-checklist)
  for remaining inherited Worker states and other coverage gaps.
- The Rust Host remains runnable as the reference and fallback.

## Standalone Iroh Host

- The [Iroh executable](../../apps/host-blood/iroh/src/main.rs) can run as a persistent Host process. It reports the endpoint address and shuts down on SIGINT or SIGTERM. A separate CLI process sends requests over Iroh while Blood handles the response.
- The [parity harness](../../apps/host-blood/tests/projects_parity.py) now checks health, Project registration, SIGTERM, and reopening the same database after restarting the Host.

## Conversation subscription fixture

- A separate Iroh client subscribes to `plan/captain` using the existing `after_seq` cursor shape. Blood turns an atomically replaced fixture into activity envelopes. Rust carries newline-delimited frames over a dedicated Iroh protocol.
- The end-to-end harness passed live delivery, health during an open subscription, reconnect and ordered replay without duplicates, and resync for a future cursor. The feed is fixture-backed and currently supports text deltas for one conversation.

## Project-to-Plan integration

  The configured web-fetch follow-up matches Rust's discovery copy and
- Assessment startup reconciliation matches the Rust startup transition.
  `toolkit_artifacts.py` ran against a rebuilt Blood Host with an inherited
  Rust database and two Iroh restarts. Reserved and running attempts
  became unknown. Partial text, completed submissions and interrupted
  rows survived both restarts. The Blood package check and build passed.
  single-Project declaration flag. The expanded fixture checks discovery,
  invocation, UTF-8 clipping and Iroh overflow readback after restart,
  while retaining the read-only assertions. Python syntax validation,
  `blood check --all-errors`, the shared library build, and
  `plan_to_delivery.py --toolkits` all passed.
- Worker scan now resolves exact registered Project names alongside IDs
  using the Host-bound grant in both the tool dispatcher and Restricted
  admission. Foreign selectors fail before reaching the scan or consent
  ledger. The scan worker passed four Restricted scan tests and seven
  Project selector tests before the admission wiring. The headless
  fixtures now exercise named selectors in Full Access and Restricted
  Workers. `blood check --all-errors`, 23 permission/continuation/scan
  tests, and the shared library build passed. Both `--restricted-single`
  and `--toolkits` passed over Iroh with fake ACP and disposable data.
The Project → Plan → agent integration runs over Iroh against a disposable
Host database and fake Vibe ACP process. The end-to-end harness verifies
Project-scoped acceptance, committed text and terminal events, duplicate
submission, transcript and cursor replay after restart, and recovery of an
unfinished turn as interrupted with its partial text. The database is the
Host's own migrated schema. A credentialed provider run is still open.

## Onboarding coordinator

The Blood coordinator supports Prepare, Start, and Message through fake
storage and agent adapters. It preserves the Mission and transcript,
commits agent deltas before exposing them, and checks the current proposal
and attempt before calling the Git review adapter. All 14 focused Blood
tests passed and package check and lint were clean.

The standalone fixture now uses a SQLite Onboarding store and appends
activity to the migrated Host journal in the same transaction as each
transcript change. It saves the exact reviewed draft and approval with
their Mission and attempt IDs before allowing completion.

## Onboarding Git review

The Blood Git adapter captures preflight changes and a bounded diff from a
detached draft worktree. Completion checks the approved proposal and the
current checkout, rejects overlapping changes, and can retry an already
applied review. Focused tests use disposable Git repositories.

Review now carries the Rust Host's remaining Git protections. Capture refuses
a changed path whose `.gitattributes` sets a `filter` driver or a
`working-tree-encoding`, and refuses more than 512 changed paths. Completion
rechecks the repository's filters, refuses a checkout with a merge, rebase,
cherry-pick, revert, sequencer, or bisect in progress, and treats `AGENTS.md`
and `.agents/sakti.json` as part of every review, so a branch that advanced
by changing a setup file is a conflict even when the draft left it alone.

## Managed draft worktrees

The [Worktree adapter](../../apps/host-blood/src/projects/onboarding/worktree.blood)
owns the draft lifecycle. `Worktree.provision` creates
`<draft root>/onboarding-worktrees/<mission id>` as a detached linked worktree
of the registered Project checkout, and `Worktree.reopen` validates a saved
`ManagedDraft` against it. Provisioning is idempotent: a repeated call
answers the same draft and leaves its edits alone, and a draft is only ever
repinned to a newer base when it is pristine. A mission ID that is not a
canonical UUID, a moved checkout, a plain directory at the draft path, a
missing draft, a draft pinned at another base, or a draft of another
repository is refused with an explicit `ReviewError` instead of being
adopted or recreated.

The seam needs `DraftRoot`, a Host-owned absolute directory that already
resolves to itself; provisioning creates `onboarding-worktrees` inside it
with mode `0700`. Ten focused tests drive the real adapter over disposable
repositories and cover creation, reopen, repeated provisioning with edits,
repinning, every refusal, the shape `Review.capture` accepts, and a replay
that reopens both worktrees and receives the already applied commit.

## Onboarding Vibe readiness and wire draft

Fake ACP tests cover the private provider working directory, one fresh
session per run, ordered text, and cleanup after refusal or malformed
output. The live readiness smoke test is opt-in and has not been run with
an account. The [Onboarding wire guide](ONBOARDING-WIRE.md) records the
fixture requests and the reference contract.

## Project-to-Onboarding integration

The [end-to-end harness](../../apps/host-blood/tests/projects_parity.py)
uses a separate Iroh client, a migrated SQLite fixture, fake Vibe ACP,
and a detached Git worktree. It exercises idempotent Prepare, Start,
Message, live output, a process kill during the first turn, and transcript
and cursor recovery. It captures a diff, rejects a stale confirmation and
completion without approval, saves explicit approval across a restart,
and applies the reviewed diff. A repeated completion returns the same
commit OID.

Verified with `blood check --all-errors`, `blood lint` (zero findings),
`blood test` (132 passed), and the shared-library build. The standalone
Iroh smoke and parity commands in the [Blood Host README](../../apps/host-blood/README.md)
both passed.

## Managed Onboarding storage

[The SQLite adapters](../../apps/host-blood/src/projects/onboarding/sqlite.blood)
run over the Host's migrated database and never create schema. The Host's
[`onboarding_missions`](../../apps/host/reylo/schema.sql) table decides a
Project's Mission identity, and `project_onboarding.document` stays the
authority for a Rust-created Mission's workflow, phase, and permission mode.
Turn state and the saved review live in `blood_onboarding`; the Host-owned
draft identity, the completion result, and the phase live in
`blood_onboarding_managed`. Migration `20261225163216_blood_onboarding_storage.sql`
adds both tables, so a fresh Host and a released Host converge on one schema.

`Store.prepare` is an atomic get-or-create that adopts an existing Rust
Mission: it keeps that Mission's ID instead of allocating a second one, and
keeps its recorded `full_access` or `accept_edits` mode and `ready` phase.
`MissionStore.stage_review` binds the exact review to the active completed
attempt and rejects a stale attempt or a second proposal. `record_completion`
refuses an unconfirmed review, records the applied commit once, replays the
same commit on retry, and rejects a different commit for the same review, so
the coordinator can recover a commit Git applied before SQLite recorded it.
Recovery interrupts the active attempt, keeps committed partial text, and
appends the matching journal event in the same transaction as every transcript
change.

Nine focused tests drive the pinned Blood SQLite engine on a throwaway
database: idempotent Prepare, reopen on a new connection, adoption of a Rust
Mission, draft identity, stale review and stale attempt rejection, approval
before completion, completion replay, the Git-ahead recovery gap, atomic
transcript and journal writes, activity paging, and restart recovery. Two Host
migration tests cover a fresh database and the upgrade from the prior tracked
schema, including preservation of the Rust document and permission mode.
Verified with `test-host --test host_db_migrations onboarding` (2 passed),
`blood test` on the onboarding tests (43 passed), and `blood lint` (zero
findings). The parity harness does not yet compare the onboarding tables
against the migration the way it does the Plan writer; the integration owner
should extend that check with the combined test.

## Managed Onboarding Iroh reads

Mission, reviewed Git diff, and paginated activity reads are registered in
the Iroh dispatcher. The standalone parity run passed on the migrated
database, including the new reads, cursor replay, and repeated completion
with the saved commit OID. This run used the existing draft fixture.

## Code Mode over PsychoScript

The toolkit layout mirrors the Rust Host under `src/toolkits/`. After the
move, `blood check`, lint, all 242 Host tests, all seven helper tests,
the helper and shared-library builds, Iroh smoke, and parity passed.

The [Code Mode toolkit](../../apps/host-blood/src/toolkits/codemode/) owns the frame
protocol, per-turn catalog, Host-side deadline, and run lifecycle. The
[Onboarding module](../../apps/host-blood/src/projects/onboarding/ready.blood)
owns `onboarding.ready` validation. Frames are newline-delimited JSON with
the same shape and 8 MiB cap as the
[QuickJS helper IPC](../../crates/codemode-helper/src/ipc.rs); a truncated pipe, a mismatched
`call_id`, a non-result frame, and an abort each map to a distinct `RuntimeError` instead of a
guess. `Calls` keeps call correlation and a total-call budget per run; `Deadline` bounds a run
on the monotonic clock and outranks whatever the runtime reports; cancellation is a service
checked before the run, before a call, and after the run.

The turn's [catalog](../../apps/host-blood/src/toolkits/codemode/catalog.blood) is the only authority a
script has: a dotted tool name becomes a JS identifier (`onboarding.ready` is reached as
`onboarding_ready`), an unissued name has no binding at all, and a name the turn did not issue
is refused rather than dropped. `onboarding.ready` keeps the Rust handler's shape — strict
arguments, summary and handoff bounds, four workflow-skill groups — and returns its
`staged`, `validated`, `already_staged`, or `rejected` JSON. Staging goes through the
`ReviewGate` seam, so a stale Mission or attempt cannot stage, `validate_only` inspects the
draft and leaves the review unchanged, and a second call in one turn cannot replace the first.

The [helper build](../../apps/host-blood/psychoscript-helper/build.sh) pins
Psychoscript v0.21.0 in its own Blood workspace. It uses the pure VM and
bridges one outstanding tool call at a time over stdio. The Host owns
the deadline, reaps the helper, and resolves the Mission and attempt for
every tool call. The managed path records the reviewed tree against the
running attempt and exposes it after successful completion. Failure or
restart recovery discards a review staged by an unfinished turn.

The test provider uses a session-scoped ACP extension. Production agent
tool discovery, worktree editing tools, explicit cancellation, and
resumption of a suspended VM are open.

## Managed Onboarding end-to-end

The standalone Iroh parity harness passed with an empty Host data
directory for drafts. Prepare created the linked worktree. Fake ACP
submitted JavaScript to the real Psychoscript helper, which validated and
staged a review through a Host binding. The harness reopened the Host,
replayed activity, applied the explicitly approved diff, and got the
same persisted commit OID on retry. A separate test used a blocked helper
process and verified that it was reaped after the deadline and that no
review was exposed.

Verification included 192 Blood Host tests, seven Psychoscript VM tests,
the helper's stdio round trip, the shared library build, Iroh smoke, and
the parity suite.

## Next slices

1. Connect the managed ACP provider to Code Mode tool discovery and scoped workspace operations.
2. Fill out the Onboarding reads, activity history, and remaining actions against the [original stream contract](../architecture/protocol.md#chat-activity-stream).
3. Run the full Rust Mission lifecycle against a database carrying [the adopted trigger guard and Plan tables](SQLITE.md).

## Specify end-to-end

The standalone parity harness seeds an approved, single-Project delivery
Mission on the migrated Host database. Blood creates its worktree, advertises
the turn grant to fake ACP, runs the correlated call in Psychoscript, and
persists the proposal and activity in the existing Specify tables. A separate
Iroh client reads the revision, replays activity after restart, and confirms
the exact revision. The harness checks that script writes land only in the
Mission worktree and that a parent-directory read is refused.

Verified with `blood check --all-errors`, `blood lint` (zero findings),
`blood test` (242 passed), the Blood shared-library build, and the Iroh
parity harness. The final run also checks a write outside the Mission's
Project and duplicate approval without an extra operation receipt.

The standalone path is enabled with `SAKTI_BLOOD_SPECIFY=1`. It currently
uses the configured Vibe defaults and a single Project per Mission.
Provider-account verification and race-safe descriptor-relative filesystem
access remain open. Keep the workspace write path in the
controlled test environment until the filesystem boundary can enforce
containment across concurrent path changes.

## Specify lifecycle and proposal validation

The [Specify lifecycle](../../apps/host-blood/src/missions/specify/lifecycle.blood)
now owns turn start, claim, append, finish, and restart recovery over the
existing Host schema. Every write commits the `specify_turns` row, its
`specify_operations` receipt, and the `chat_stream_events` envelope in one
`BEGIN IMMEDIATE` transaction. An exact repeated start replays the saved
queued turn; overlap is refused as busy, and a conflicting
retry with a request-id conflict. Recovery ends running turns as interrupted
while retaining their committed partial reply and leaves queued work for the
runner.

The [validator](../../apps/host-blood/src/missions/specify/validation.blood)
mirrors the Rust checks for the 48 KiB body, the 64 KiB serialized revision,
Project membership, and the deliverable identity, ownership, prerequisite,
reference, and cycle rules. A successful turn promotes its staged proposal
in the completion transaction; a failed or interrupted turn drops the staged
proposal, so `review` never exposes an uncommitted revision. Confirmation acts
on exactly the current revision, records an operation receipt, and replays the
same confirmed result across restart. The Rust-shaped optional
`verification_check` field decodes when reading adopted revision rows.

Focused checks: `blood test src/missions/specify/__test__/validation_tests.blood`
(8) and `blood test src/missions/specify/__test__/lifecycle_tests.blood` (3).
The lifecycle layer needs no schema change; proposal staging reuses
`specify_operations` with `kind='save'` and `result_key='pending'`. Gaps for
integration: `contract.Proposal` cannot express `verification_check` or
reference selections, and the public `Specify` service still needs the
scope-derived turn/revision mapping.

## Scoped workspace tools

The [workspace tools](../../apps/host-blood/src/toolkits/workspace/files.blood) now serve
`workspace.read_text`, `workspace.search_text`, and `workspace.write_text` behind
the shared [`Files`/`Access` contract](../../apps/host-blood/src/toolkits/workspace/contract.blood).
Every call takes its `RunScope` and Project from the turn, asks `Access` for the
grant, and never derives either from script arguments. A stale attempt and an
ungranted Project are refused before the filesystem is touched.

Path policy lives in [paths.blood](../../apps/host-blood/src/toolkits/workspace/paths.blood):
a request is a plain relative spelling (no `..`, absolute path, `.`, empty or
doubled component, NUL, or `.git`), and the resolved path must still sit under the
canonical mount root. A symbolic link out of the mount is refused on read, on
search, and on write, and search never follows or reports links at all. Reads and
writes are bounded at 1 MiB, reads refuse binary and multiply-linked files, search
skips `.git`, binary, oversized, and multiply-linked files and answers sorted,
deduplicated relative paths, and a search bound trips `limit_exceeded` instead of
silently truncating.

Writes are compare-and-swap against the whole previous contents (absent means
creation only) and publish through `std.sys.Fs.write_atomic`, so a stale value, a
read-only grant, a replaced path, or a non-directory parent leaves the target
unchanged and no temporary sibling behind. `write_text` rechecks the attempt and
re-resolves the path immediately before the effect.

Focused checks: `blood test src/toolkits/workspace/__test__/paths_tests.blood` (4) and
`blood test src/toolkits/workspace/__test__/files_tests.blood` (10), both against real
disposable worktrees. The binding shapes, bounds, failure codes, and the
filesystem limits for race-safe containment are in the
[binding handoff](briefs/specify/workspace-bindings.md). Gaps for integration:
`std.sys.Fs` has no descriptor-relative mutation, so containment keeps a
resolve-to-rename window the Rust Host closes with `openat2`; the contract's
`Error` has no not-text variant; and `search_text` cannot report truncation.

## Specify Iroh wire

The [Specify wire slice](../../apps/host-blood/src/transport/specify_wire.blood)
serves `POST /v1/missions/{id}/turns`, `GET /v1/missions/{id}/conversation`,
`GET /v1/missions/{id}/specification`,
`POST /v1/missions/{id}/specification/approval`, and
`GET /v1/chat-stream/specify/{id}` against the
[`Specify` contract](../../apps/host-blood/src/missions/specify/contract.blood). A
new turn answers `202`, its exact replay `200`, and a changed text under the
same `request_id` `409 request_id_conflict`. Confirmation acts on exactly the
saved revision: repeating it returns the same confirmed review, a stale
revision is `409 stale_revision`, and revision `0` is `400 invalid_request`.
The activity page reuses the shared envelope and `before` cursor, with the page
size fixed at `ACTIVITY_PAGE_LIMIT`.

Every projection reads only the contract, so no checkout, worktree, draft, or
absolute path can reach a reply; the test scans every body to pin that. Narrower
than the Rust router: turns are identified by `request_id`, there is no cancel
or revision-save route, `recovery_build_id` is refused with `422
recovery_unsupported`, approval has no operation `request_id` (the revision is
the replay key), and a stale approval omits the authoritative specification.
The integration owner still registers these routes in `iroh_dispatch` and wires
the real service; the route seams are listed, with parity examples, in the
[Iroh wire handoff](briefs/specify/iroh-parity.md).

Focused check: `blood test src/transport/__test__/specify_wire_tests.blood`
(12 passed), with `blood check` and `blood lint` clean.

## Build approval through Worker diff

The [Iroh runner](../../apps/host-blood/src/transport/build_runtime.blood)
selects a saved Blood Build authorization, materializes its single Work Slice,
and claims a fresh attempt before starting ACP. The Worker pins the approved
Project base in a managed worktree and saves its diff and terminal activity
through the [Work Slice store](../../apps/host-blood/src/missions/work_slices/slices.blood).
Recovery interrupts running attempts and leaves queued slices available.
This slice ends at `awaiting_integration`.

The [separate-process parity harness](../../apps/host-blood/tests/projects_parity.py)
uses an approved Specify revision and fake ACP with real Psychoscript. It
checks stale revision refusal, the resulting worktree diff, and saved
activity replay over Iroh after restart. Repeating Build approval returns the
same authorization with one provider prompt across both Host processes.
The original checkout has no Worker edit.

`nix develop -c test-host --test host_db_migrations --no-fail-fast` passed all
14 cases. The final-report upgrade fixture now starts from the historical
Reylo migration prefix. `fmt-check`, `build-host`,
`blood check --all-errors`, `blood test` (278 passed), `blood lint` (zero
findings), the shared-library build, Iroh smoke, and full parity passed. The
run rebuilt the Blood shared library and reused the Iroh probe and the pinned
Psychoscript helper.

## Integrate a Work Slice and Verify

With `SAKTI_BLOOD_VERIFY=1`, the standalone runner applies one completed
Worker patch to a private Git index at the frozen Build base and publishes a
deterministic commit to the Host-owned Mission ref. Replaying the same result
returns the same commit. A divergent ref or conflicting patch preserves the
Worker result and records an integration blocker. The registered checkout,
target ref, and Worker worktree retain their existing contents.

The [delivery receipt](../../apps/host-blood/src/missions/integration/results.blood)
links the approved revision, Worker attempt, published commit, and review
verdict. The Work Slice reads as integrated once the commit is recorded.
Verify checks an approved pinned-base script in Bubblewrap against the
integrated commit, then gives the frozen specification and patch to a
tool-free ACP reviewer. A pass opens `in_review`. A failed check blocks
review, and recovery records an interrupted reviewer with the pinned
commit intact. Worktree-sourced scripts remain blocked in this slice.

The Iroh parity harness checks the published commit with Git, verifies that
the original checkout still has its previous head, exercises passing and
failing pinned checks, and verifies both completed and interrupted review
recovery in separate Host processes. It uses fake ACP and real Psychoscript.
The delivery projection reads the receipt and diff in one SQLite snapshot;
the store waits briefly on WAL lock contention.

Verification passed with `fmt-check`, `build-host`,
`test-host --test host_db_migrations --no-fail-fast` (14 passed),
`blood check --all-errors`, `blood test` (286 passed), `blood lint`
(zero findings), the rebuilt shared library, Iroh smoke, and full parity.
The run reused the Iroh probe and pinned Psychoscript helper.

## Single-Project Merge and Done

Verify now records a review ID, target branch, and exact target tip alongside
the Mission commit. An explicit Merge approval over Iroh queues those pins
in SQLite. The Git runner prepares an expected-old ref transaction, updates
the clean registered checkout, and commits the target and operation witness
together. The Merge receipt records Done. If the process stops after the
Git commit, a later tick observes that witness and records the same outcome.
An ambiguous checkout blocks the operation without an automatic reset.

The [parity harness](../../apps/host-blood/tests/projects_parity.py) covers
incorrect review IDs, replay and conflicting request IDs, fast-forward and
checkout contents, receipt recovery, a dirty checkout, and a moved target
that returns the Mission to blocked Verify. This slice accepts a reviewed
fast-forward for one Project. Reviews created before target pinning cannot
authorize Merge. Combined review for diverged targets and Merge across
several Projects remain follow-on work.

Verified with `fmt-check`, `test-host --test host_db_migrations --no-fail-fast`
(14 passed), `build-host`, `blood check --all-errors`, `blood lint` (zero
findings), `blood test` (290 passed), the rebuilt shared library, Iroh smoke,
and the full separate-process parity run.

## Combined review of a diverged target

Verify computes the candidate from immutable Mission and target commits.
For divergence it builds a deterministic two-parent commit, runs the
approved check against that tree, and gives the read-only reviewer its
diff from the target. A passing verdict stores the candidate and a new
review ID. Merge recomputes the candidate from the same pins before the
existing Git transaction and records its commit in the receipt.

`POST /v1/missions/{id}/verify/retry` queues a fresh review after a blocker
without rerunning the Worker. An unresolved Git conflict records
`merge_conflict`; the target checkout retains its content and tip.

Verified with `fmt-check`, 14 Forge migration tests, `build-host`,
`blood check --all-errors`, 290 Blood tests, zero lint findings, shared
library build, Iroh smoke, and full separate-process parity. The parity run
covers fresh approval for the two-parent candidate, replay after restart,
and a conflicting candidate that leaves the target unchanged.

## Multi-Project delivery

With `SAKTI_BLOOD_MULTI_PROJECT=1`, Build admission reads Git pins from the
registered checkouts. The scheduler grants two Worker slots and waits for
durable prerequisite integration receipts. Each Project has a Mission ref
and each attempt has a detached worktree. Verify checks all candidates and
records one review for the graph. Merge preflights the ordered pins before
Git effects and preserves receipts across a partially applied operation.

The [Iroh acceptance harness](../../apps/host-blood/tests/multi_delivery.py)
starts from an approved revision in the migrated database with API and
desktop Projects. It exercises simultaneous ACP Workers, a dependent slice
on the new Mission tip, Bubblewrap checks, one combined review, a missing
checkout before any Merge effect, and a dirty second checkout after the
first Project lands. A restart and a fresh approval complete the second
Project using the saved receipt for the first.

Verified with `fmt-check`, 14 Forge migration tests, `build-host`, the
locked Forge Iroh probe build, `blood check --all-errors`, `blood lint`
with zero findings, and 300 Blood tests. Rebuilt the Blood shared library,
passed Iroh smoke, and ran the multi-Project acceptance and the existing
parity harness as separate processes.

## Plan to multi-Project delivery

The Iroh Mission proposal captures a completed Plan turn and validates the
chosen Projects against that turn's registered scope. Approval writes the
Mission and canonical Project membership together. Specify mounts each
member's managed draft, fences access to the active turn, and retains an
optional pinned-base check on the saved revision.

The [Plan-to-delivery harness](../../apps/host-blood/tests/plan_to_delivery.py)
starts with Project registration and a blank migrated database. It uses
fake ACP and real Psychoscript to drive Plan, Mission approval, a shared
Specify DAG, parallel Build, Verify, and Merge through Done. It restarts
before Specify approval and replays persisted writes after Merge.

The narrow DAG verifier matched 14 recorded and 16 custom held-out cases,
and its canary rejected altered outputs and exit codes. This comparison
covers shared deliverable graph rules. The Blood pinned-base check across
all Project candidates is covered by the Iroh flow.

Verification passed with 308 Blood tests, `blood check --all-errors`,
zero lint findings, a rebuilt Blood shared library, and Iroh smoke. The
Plan-to-delivery, multi-Project partial Merge, and original parity harnesses
all passed. Mission approval uses the existing Reylo schema. The Rust Host,
Iroh probe, and Psychoscript helper were reused.

## Mission Recovery & Control

- The [wave briefs](briefs/mission-recovery/README.md) freeze the shared
  Iroh request types, attempt generation, and test boundaries.
- The typed translation emitted two Worker admission predicates. Blood
  package check passed for the starter. The differential verifier matched
  all 32 flag combinations on the projected Rust predicates and passed the
  canary and gate. SQLite, process cleanup, and restart are outside this
  comparison.
- The multi-Project Iroh runtime accepts Pause, Resume, Cancel, and Retry.
  Resume keeps the attempt and draft at their original base and increments
  the run generation. Retry allocates a new attempt. Permission modes are
  persisted per Mission. The current Worker adapter blocks unsupported
  restricted modes before launching ACP.
- Repair accepts new slices against the current review after Verify requests
  changes or Merge blocks. Earlier integrations and per-Project Merge
  receipts stay available. Merge admission checks the current review inside
  its write transaction, so a superseded review cannot authorize delivery.
- The separate-process recovery scenario reaches Done with two disposable
  repositories, real Psychoscript calls, and fake ACP. It covers a restart
  between Pause/Cancel and Resume/Retry, retained edits, exact command
  replay, restricted-mode dispatch, and fresh Verify after repair.
- Verification passed with 321 Blood tests. After the final lint cleanup,
  the four repair tests, Blood shared-library build, Iroh smoke, and the
  recovery scenario passed again. Blood lint reported zero findings.
- The ordinary Plan-to-delivery scenario remains intermittent during Plan
  and Specify, before Build starts. A build from `f9674794` also returned
  a Plan subscription frame without the expected event on a repeat run.

## Worker Permissions & Provider Runtime

- Blood classifies Worker workspace tools by Mission permission mode. The
  SQLite ledger binds an approval to an exact action and live generation
  and grants one consumption. The guard rechecks the run before dispatch,
  including reads and edits that do not need approval.
- The multi-Project Iroh Host lists permissions and accepts Allow or Deny.
  Single-Project and multi-Project Build both block restricted modes
  before launching the current Vibe adapter.
- The controlled acceptance fixture uses the production SQLite gate,
  shared Iroh handler and real workspace file layer. It exercises Allow,
  Deny, exact replay, stale generations and the resulting filesystem
  effects. Public recovery exercises both restricted-mode blocks and a
  stale answer before completing delivery with fake ACP in Full Access.
- End-to-end approval with a live restricted provider still requires a
  provider that can enforce Host-mediated tool access.
- `blood check`, all 338 Blood tests, the shared-library rebuild, and
  Iroh smoke passed. Recovery over separate processes passed on rerun
  after one Specify fixture run ended with `harness_failed`.

## Restricted Worker Runtime

- Multi-Project Build can dispatch an explicitly configured local ACP
  runtime through Bubblewrap and the Host-mediated workspace dispatcher.
  Native Vibe remains Full Access only. Single-Project restricted dispatch
  is still blocked.
- The guard derives the permission ID from the validated action and live
  run. Pending consent releases the helper. The provider can retry the
  exact action while the turn is active. Allow is consumed once, Deny
  produces no effect, and unresolved permissions prevent a successful
  Worker handoff. Resume and Retry require fresh consent.
- The public Mission history lists the latest 100 permission records
  across attempts and generations. Public responses exclude raw tool
  arguments and workspace file contents.
- The `--restricted` acceptance scenario uses two disposable Git
  repositories, real Psychoscript, a confined fake ACP, and a restarted
  Iroh Host. It drives Allow and Deny through the public routes and verifies
  which edits land at Merge. No real provider account was exercised.
- Verification passed with `blood check`, 354 Blood tests, the shared
  library rebuild, Iroh smoke, and both `--restricted` and `--recovery`
  separate-process scenarios. The final restricted run includes a crash,
  Resume and Retry, expired and stale consent, public Allow and Deny,
  and the expected durable Git effects.

## Host Bootstrap & Local Cutover

- `sakti-host-blood --data-dir DIR` holds the Rust-compatible data lock,
  embeds the shared Reylo migrations, and persists the local Iroh identity.
  The wrapper includes the Blood library, probe, and pinned Psychoscript
  helper. The old explicit-database probe mode remains available.
- Worker recovery, repair, and permission tables are part of the shared
  schema. A packaged restart no longer mistakes them for unmanaged drift.
- Verified 18 bootstrap/identity/ownership tests and 14 Rust migration
  tests with Forge. The assembled development Host passed fresh startup
  through Done and a stable endpoint ID and cursor replay after restart.
- The final `nix build .#sakti-host-blood` output passed Iroh smoke and
  `packaged_bootstrap.py` with fake ACP and the packaged Psychoscript
  helper. Both a fresh data directory and a pre-wave Rust snapshot
  reached Done. A second Host was refused while either runtime held
  the lock. The snapshot retained its Project and the restored backup
  reopened in Rust. The packaged client fixture reconnects from its last
  cursor when the subscription reports transient `stream_unavailable`.
- Restore a pre-cutover backup for rollback. The Rust Host read Projects
  from a database after Blood delivery, but Rust's Build service then
  failed with `store_unavailable`. In-place handback of live Mission state
  remains open.

## Mission Lifecycle Parity

- The Iroh Host exposes a Mission lifecycle snapshot and Resume All.
  Resume All requeues host-interrupted work with the retained Worker
  attempt and worktree. It records per-item progress for replay after a
  partial failure. Paused and cancelled Workers keep their explicit
  Resume and Retry paths.
- Specify supports cancelling an active turn, saving against the exact
  previous revision, and opening a read-only recovery turn tied to the
  approved Build. The recovery runner passes the Build's revision and
  blocked slice context to ACP without granting workspace tools.
- Work Slice adjustment updates the delivery graph transactionally,
  stores the retired state and attempt, and fences new claims and stale
  Worker controls. Verify checks the active graph before starting.
  Build approval replay returns the original graph, while the Build
  read reflects the active slices.
  The canonical Build route shares the delivery graph for one or more
  Projects. Older Blood graphs with a `preparing` authorization remain
  eligible for adjustment and Build-bound recovery.
- The [shared Reylo migration](../../apps/host/reylo/migrations/20261226120002_blood_mission_lifecycle.sql)
  adds the adjustment and Resume All journals. All 14 Rust Host migration
  tests passed.
- The [lifecycle scenario](../../apps/host-blood/tests/plan_to_delivery.py)
  drove Cancel, Save, Build-bound recovery, and Work Slice adjustment over
  Iroh with fake ACP and real Psychoscript. It killed the Host during
  Build, reopened its database, verified retained edits on the resumed
  attempt, and checked the replacement slice's file after Merge reached
  Done. The scenario registers and approves its Mission through the
  public routes.
- `blood check`, all 370 Blood tests, the shared-library build, and the
  Iroh health and unknown-request smoke passed. Both the `--lifecycle`
  and `--recovery` Iroh scenarios reached Done.

## Agent Configuration & Selection

- The [wave briefs](briefs/agent-configuration/README.md) record three
  typed translation starters. The generated Blood package and shared
  contract passed `blood check` before dispatch.
- Catalog, profile/model preferences, role preferences and selection, and
  Iroh settings wire passed 5, 4, 4 and 5 focused tests respectively.
  The integrated Blood package passed `blood check`.
- The additive Build selection migration passed all 14 Rust migration
  tests with Forge. Canonical Build captures Worker and Verify
  selections together. Already admitted Builds without a binding use
  the managed default on recovery.
- The separate-process `--agent-configuration` Iroh scenario ran a
  Mission through Done. Two fake ACP profiles used distinct models.
  Updating preferences while Workers were active left their Build
  snapshots intact, including the downstream Verify selection. After
  restart, Plan and Specify replayed their previous turns and a new
  Plan turn used the new default.
- `blood test` passed all 388 tests. Iroh passed the health and
  unknown-request smoke checks and the `--lifecycle` regression.

## Global Plan & Exploration

- The [wave briefs](briefs/plan-exploration/README.md) describe the scoped
  Exploration, Project pinning, read-only evidence, and cancellation
  contracts. The Forge-backed typed translation produced both helper
  bodies and the generated package passed `blood check`.
- Scoped Plan turns now link to durable Exploration records. The
  Iroh Host serves lookup and cancellation, and the Plan ACP runner
  can read and search the immutable Git pins through Code Mode.
- Git pinning passed five focused tests, including linked worktrees,
  rejected checkout identity changes, and full immutable commit IDs.
- Exploration storage passed five focused tests, 13 Plan SQLite tests,
  and two Mission approval tests. Scope pins, partial findings, and
  terminal state update within the corresponding Plan transactions.
- The evidence lane passed two focused tests for immutable reads,
  scope and path guards, and the shared excerpt budget. Cancellation
  passed three focused tests for durable replay and late-write fencing.
- The cancellation receipt migration passed 14 Forge Host migration
  tests and the Rust Host rebuilt.
- The [Iroh acceptance scenario](../../apps/host-blood/tests/plan_exploration.py)
  passed pinned reads after HEAD moved, live cancellation with a reaped
  provider, retained partial findings, identical acceptance replay,
  and reopening the same Exploration and cursor after restart.
- All 403 Blood tests, Iroh smoke, and the Agent Configuration and
  Mission Lifecycle delivery regressions passed.

## Project & Mission Workspace

- The [wave briefs](briefs/project-workspace/README.md) capture the
  Project file and Git reader, Mission views, script discovery, and
  managed runs. The typed translation produced three helpers. Both the
  generated package and the shared contract passed `blood check`.
- The managed run migration passed 14 Forge Host migration tests.
  Blood owns the script journal and admission. The Iroh process owns
  the native child handles through a narrow callback.
- Both script lanes passed five focused tests. Separate Iroh processes
  verified script reuse, stop-before-restart, retained stdout and stderr,
  graceful shutdown recovery, and two-Project Mission views after Merge.
  The Mission view read committed content even after an edit in the
  registered checkout.
- Project views passed three focused tests, including non-UTF-8 path
  identity. An oversized untracked file with a non-UTF-8 name may show
  an unavailable patch while retaining its path identity.
- Mission views passed three focused tests for partial availability,
  current Worker filtering, and Mission membership. The worker kept
  the live-workspace guard and moved receipt filtering out of a
  correlated subquery that bsqlite rejected.
- All 419 Blood tests passed. The Iroh Host was rebuilt with Forge
  and the shared library passed the Iroh health and unknown-request
  smoke checks.
- Script launch requires a verified live workspace. A commit-only
  Mission member can expose its manifest and refuses launch. Recovery
  preserves the latest observed output and changes interrupted run
  records without relaunching a script.
- The final Workspace Iroh run also reopened a Project-only database
  that predates the script journal. The script-run tests passed again
  after that compatibility fix.

## Toolkits & Managed Skills

- The [wave briefs](briefs/toolkits-skills/README.md) cover role grants,
  scoped script control, a revisioned local skill registry, and pinned
  skill delivery. Forge-backed typed translation generated three helpers,
  and the shared contracts and generated package passed `blood check`.
- Four Pi Wireloop DeepSeek workers implemented the lanes. The Iroh
  registry routes publish local Markdown revisions, list metadata,
  and set enablement. Active full-access Workers receive a Project-
  and generation-scoped grant for `manage_script` and `read_skill`.
  The Host stops scripts owned by the attempt after the turn settles.
- The six additive registry and delivery tables passed all 14 Forge
  Host migration tests. All 439 Blood tests passed, and the rebuilt
  library passed Iroh health and unknown-request smoke.
- The Toolkits Iroh scenario reached Done with fake ACP and real
  Psychoscript. It verified Project-scoped skill metadata, pinned skill
  content across publication of a newer revision, cross-Project script
  refusal, process cleanup, and the exact attempt receipt after restart.
  The first run returned `store_unavailable` at Merge. Two subsequent
  runs reached Done.
- The Restricted Worker and Workspace Iroh regressions passed.
- The grants, scripts, and delivery workers each kept one of the three
  translated helpers. Their focused suites reported 5, 6, and 5
  passing tests respectively. Worker feedback identified ownership
  adjustments and transient shared-package compilation failures
  during parallel edits as sources of extra iteration.
- Managed skill download and installation, live grants for other agent
  roles, and Client work remain open.

## Host capabilities in progress

- The [wave briefs](briefs/host-capabilities/README.md) cover Skills,
  activity reconnect, Project Clone, and Iroh peer connectivity. Typed
  translation generated three rule helpers. The generated package and
  the Blood Host with in-place starters passed `blood check`.
- Four Pi Wireloop DeepSeek workers own the implementation lanes.
  Shared wiring and Iroh E2E remain with the integration owner.
- Peer policy is wired to the standalone Host. Six focused Forge tests,
  legacy Iroh smoke, and a separate-process test of allowed and refused
  identities on both ALPNs passed. The direct test uses remote policy
  on loopback. Relay and cross-machine connectivity are still unverified.
- The native Activity subscriber is wired into the standalone Host with
  separate timeouts for opening the stream and writing frames. Four Forge
  tests passed for reconnect, resync, slow-consumer isolation, and shutdown.
  Plan Exploration E2E verified two live subscribers against fake ACP and
  durable cursor replay after restart. This run used the rebuilt probe
  and the existing Blood library. Rerun with the combined wave build.
- Skills install and local inventory routes are wired. The startup hook
  adopts existing Rust-managed installs after database preparation.
  Reylo added three supporting-file and install receipt tables, and all
  14 Forge Host migration tests passed. Plan Exploration E2E passed
  against rebuilt artifacts with a fixture install, Rust skill adoption,
  a supporting-file read after editing the source, live reconnect, and
  restart. All 15 focused Blood Skills tests and Worker Toolkits Iroh
  regression passed. Project inventory publication still needs a live hook.
- Project Clone now accepts the standard Iroh request envelope. All nine
  focused clone and wire tests passed. The standalone Host test cloned a
  local fixture through the Git launch seam, rejected an existing destination,
  preserved failed clone output, and reopened the completed registration.
  A separate health request finished while Git was held. The Iroh runtime
  keeps the Blood library loaded until its blocking request threads exit.
- The rebuilt probe and library passed Clone, peer admission, Plan
  Exploration and Worker Toolkits through Merge after integration. One
  Worker Toolkits run returned `harness_failed` in the API slice. The
  next run reached Done. The fixture now reports provider tracebacks
  when polling the review times out.
- The combined suite passed all 455 Blood tests, all 28 Forge Iroh
  tests, and Iroh health and unknown-request smoke.

## Host Release Candidate

- The [wave briefs](briefs/host-release-candidate/README.md) define
  four lanes and one packaged acceptance flow. Typed translation
  generated the workflow name and Worker generation helpers. Both the
  generated package and Blood Host with the in-place starters passed
  `blood check`.
- Four Pi Wireloop DeepSeek workers own implementation. The parent
  retains the combined Iroh E2E, shared runtime wiring, and migrations.
- The parent verified `plan_to_delivery.py --restricted-single`
  against the previous wave's artifacts. A one-Project common graph
  reached Done after a hard Host stop, stale consent refusal, Resume All
  with the same attempt, and new consent on the next generation.
  Legacy Build compatibility remains in scope for the Worker lane.
- Legacy Rust Build recovery now refuses an interrupted Build Leader
  generation explicitly, and the scheduler leaves its existing Build
  untouched. A legacy Restricted Worker cannot fall back to Full Access.
  The focused recovery, legacy Build, scheduler and lifecycle suite
  passed all 21 tests after aligning the fixture with the migrated
  Resume All schema.
- The existing probe passed direct Iroh admission across two isolated
  Linux network namespaces joined by a veth pair. An allowlisted client
  could use both ALPNs and an unlisted client was refused on both.
  The rebuilt probe also passed direct and relay-only acceptance with
  separate processes. In the relay-only run neither endpoint had a
  direct IP transport. Both modes refused unlisted clients and replayed
  from the last cursor after disconnect. The local relay used HTTP.
  Connectivity between physical machines and HTTPS relay remain unverified.
- The cutover fixture in `apps/host-blood/tests/cutover_fixture.py`
  creates a disposable Rust-written single-Project snapshot through the
  Rust Host API with a fake ACP provider: registered repository,
  approved Specification revision 1, ready Build worktrees, an
  interrupted Build Leader graph turn, and a manifest recording the
  source release, IDs, and matching base/worktree/branch OIDs. Its
  `create`, `adopt`, and `restore` steps are also exposed through
  `packaged_bootstrap.py`. Fresh-root copies relocate SQLite/Git paths
  and filesystem directory identities without mutating the snapshot.
  `restore` reopened the saved Mission in Rust, read the same Build and
  project diff, accepted Resume All, and refused a replacement Build
  retry with `build_in_progress`.
- The parent's `packaged_bootstrap.py active NIX_PACKAGE RUST_HOST_BINARY`
  acceptance case checks the inherited Build ID, an explicit legacy
  resume refusal, unchanged Git heads, and Rust restore. It passed
  using the development launcher with rebuilt artifacts.
- The Reylo workflow migration passed all 14 Forge migration tests.
  Approved workflow instructions are loaded by exact revision for Plan,
  Specify, Worker and Verify. The development Toolkits Iroh test reached
  Done with those instructions, scoped script control and structured
  Worker edits. It seeds an approved workflow and verifies that a newer
  registry revision does not replace the required prompt instructions.
- The post-integration Restricted single-Project Iroh test reached
  Done after crash, Resume All and fresh approval. The combined Blood
  suite passed 469 tests. A subsequent atomic Onboarding confirmation
  change passed `blood check` and all 20 focused Workflow and Onboarding
  tests.
- The Nix package passed active Build cutover and Rust restore. Blood
  retained the inherited Build and refused both resume and replacement.
  The package independently reached Done on a fresh database with
  approved workflow instructions and on an adopted Rust Project
  snapshot. The packaged probe passed relay-only admission and cursor
  replay against the local fixture. Its release artifacts also passed
  the single-Project Restricted Worker crash and Resume All scenario.
  All 30 native Iroh tests passed through Forge.

## Host handoff and recovery

The [wave briefs](briefs/host-handoff/README.md) assign the four
implementation lanes. Typed translation generated the inherited
generation predicate and Blood Host passed `blood check` with the
in-place starter. The parent owns the integrated E2E.

- The Restricted Worker lane passed 25 focused tests in isolated
  packages. The shared integration now exposes all patch targets to
  the approver without exposing the patch body. The Iroh acceptance
  test covers a fresh structured edit approval and an approved move
  and delete after crash recovery. The shared package and E2E checks
  passed with the rebuilt Blood library. The standalone Mission landed
  the approved edit, move and delete after the restart.
- The parent ran direct and HTTPS relay-only admission and cursor replay
  across isolated Linux network namespaces. The Docker version also
  passed with separate Host and client containers. In the relay case,
  only the HTTPS relay joined both internal networks. Both probes used
  the generated CA with normal certificate verification. These runs
  simulate separate machines on one physical Docker host.
- Plan Exploration Iroh passed against a rewritten catalog head.
  The Plan turn still read revision 1 Markdown and supporting file
  after revision 2 and its different file were stored.

- The Active Build cutover E2E passed with the rebuilt development
  launcher. It adopts a real Rust-written snapshot and retains the
  Build identity. It kills Blood with an approval pending, refuses the
  stale decision after restart, resumes the same Worker attempt with a
  new generation, and lands one Git commit touching the approved
  file through Verify and Merge. Replaying both Resume All requests
  and Merge after another restart leaves the Git tip unchanged. Rust
  reopens the saved snapshot with the original Mission and Build IDs.
  Handoff supports a ready inherited Build before Rust Work Slice
  attempts exist. Unsupported inherited states retain explicit refusal.
- All 483 Blood tests, 14 Rust Host migration tests, and 32 native
  Iroh tests passed. Native Iroh and Rust Host builds used Forge.
- The Nix release package passed active cutover, fresh bootstrap,
  adoption of a Rust Project snapshot, and direct and HTTPS relay
  Docker runs. The restore fixture waits for Rust to reattach the
  Worktree when its diff route briefly returns `worktree_not_ready`.
  Plan Exploration also passed with the release Blood library.
- Current Iroh acceptance is single-machine. The verified Docker and
  network namespace runs cover direct and HTTPS relay-only admission
  and cursor replay with isolated local Host and client environments.

## Host inspection APIs

- The [open acceptance checklist](MAP.md#open-acceptance-checklist)
  records gaps found by comparing the mounted Rust routes with Blood
  dispatch and previous E2E verification. The
  [wave briefs](briefs/host-visibility/README.md) cover Mission/proposal inventory,
  Worker attempt history and blockers, Worker integration receipts,
  and runtime/model capability inventory.
- Typed translation ran via Forge using the extracted Rust Work Slice
  ID predicate in `.scratch/blood-rewrite/host-visibility/rules.rs`.
  `ba.py translate ... --rustc` emitted one body with zero blocked
  functions or diagnostics. The generated package passed `blood check`.
  The in-place predicate uses the same length and ASCII rules. No
  standalone runtime comparisons were run by the translator.
- The in-place starter passed `blood check`. The parent prepared
  `tests/host_inspection.py` to compare empty collection/model replies
  with Rust and inspect real Worker attempts and receipts after
  restarting a completed Blood Mission. The baseline test reached
  the expected gap, HTTP-style 404 for the Blood Mission collection
  carried over Iroh.
- The Worker integration receipt handler is connected to Iroh. It reads
  current Blood integration receipts and the Rust `wi_current` view.
  The projection excludes failed or interrupted Worker attempts that
  never reached integration, matching the Rust view's completed-attempt
  requirement. The isolated package passed `blood check` after wiring,
  and all five focused inventory and route tests passed after the
  projection correction.
- The headless `tests/host_inspection.py` run passed against a rebuilt
  Blood library. It compared empty collections and a disposable Pi
  model profile against Rust, completed a three-slice Blood delivery
  with fake ACP, then read its board card, attempts, blockers and
  exact integration receipts after restart. It also compared full
  board, proposal, blocker and integration collections from matching
  disposable copies of a Rust-written snapshot. The board now uses
  the persisted Blood lifecycle for Blood-managed deliveries.
- The shared package passed `blood check` and all 505 tests in
  `blood test`. `git diff --check` passed.
- The Worker attempt handoff confirmed three focused route tests
  and a clean lane lint. Its files and the parent Iroh dispatch
  are present in `fceb3b99`.
- Remaining parity includes the Pi profile's same-user ownership
  check and proposal/Leader fields that the existing Blood write
  contracts do not store. These have explicit checklist entries.

## Mission commands and revision evidence

- The [wave briefs](briefs/mission-commands/README.md) start from
  inspection commit `fceb3b99`. The four lanes cover structured
  proposal input and revision, Specification references, Build
  preview, and Worker integration retry.
- The Forge-backed `ba.py --rustc` run translated two Git reference
  predicates with zero blocked bodies and zero diagnostics. The
  generated package and the adapted, in-place starter passed
  `blood check`.
- Four Pi DeepSeek lanes were dispatched. The parent added a
  headless Mission delivery harness with a pre-Build checkpoint
  and a restart checkpoint for revision history and preview reads.
  Against the inspection-wave binary it reached approved
  Specification and reproduced the missing revision endpoint
  (`404 unknown_request`).
- The four handlers are connected to Iroh. Reylo generated and
  applied the integration-retry receipt migration on a disposable
  upgrade database. All 14 Forge Host migration tests passed and
  the Iroh probe rebuilt with the new migration.
- Both focused integration-retry tests passed with parent dispatch
  in an isolated package. A fresh failure can be retried on the
  same attempt using a new request ID, while an older request ID
  replays its own receipt. Tests cover a changed ref and stale
  attempt without repeated Git effects.
- The first shared focused run passed 12 of 13 tests. The
  Specification reference wire test returned a JSON decode error
  and was sent back to its lane owner.
- The parent rebuilt the Blood library and ran the headless Mission
  Commands scenario. It passed on rerun, including reviewed Build
  preview, Specification revision reads after restart, stale retry
  refusal and structured proposal create/revise/replay. An earlier
  run returned `store_unavailable` on the Build preview read. The
  preview lane is checking its SQLite busy handling before commit.
- The proposal handoff reported four focused tests and nine
  approval/inventory regression tests in an isolated checkout.
  Structured create/revise preserves evidence and reviewed Project
  pins. Structured approval is a separate open port item, including
  effective Leader selection, permission mode and attempt creation.
- After the preview read started using the shared SQLite opener,
  the shared package passed `blood check` and a ten-test focused
  run including the previously failing Specification reference
  test. Headless Mission Commands also passed with an exact
  origin-filtered proposal collection assertion. Earlier runs
  observed intermittent Merge and Plan storage errors. The new
  Plan completion poll has a deadline and retries only the known
  transient read response.
- The integrated package passed all 521 Blood tests. The Mission
  Commands wave is verified for the new routes, with structured
  approval and retry of Rust-owned integrations still tracked.
- The final lane handoffs match the committed revision. The failing
  reference fixture needed a Git `PATH` in the test environment.
  Markdown-only Specification saves still need to inherit references
  and check snapshots, now tracked in the port map.
- Full Toolkit parity takes priority for the next wave. The
  [Toolkit checklist](MAP.md#open-acceptance-checklist) now names
  the Rust tool families and the role, dispatch and recovery
  acceptance needed to close them.

## Toolkit parity

- The [wave briefs](briefs/toolkit-parity/README.md) start from
  Mission Commands commit `e8c4ed8e` and identify the first four
  lanes. The port map tracks the remaining Toolkit families.
- The Forge-backed `ba.py --rustc` run emitted the discovery
  selector with zero blocked functions and diagnostics. The
  generated package and the in-place starter passed `blood check`.
- All four lanes were dispatched to Pi DeepSeek. The parent runs
  the headless Toolkit baseline and integrated acceptance.
- The pre-wave `plan_to_delivery.py --toolkits` baseline passed
  with the Mission Commands library. It reached Merge and restart
  with fake ACP and verified script cleanup and pinned skill receipts.
- An isolated build with live discovery integration passed the
  eight catalog/discovery tests and the Toolkit E2E. The fake
  Worker searches its grant, uses `tool_call` to read an allowed
  file and receives a refusal for an ungranted Specify tool before
  the delivery completes. Full declaration metadata is still open.
- The Code Mode artifact read route is wired using the
  descriptor-relative reader. The lane's five focused tests
  passed. The isolated public Iroh scenario used the shared
  Rust schema and verified byte-bounded UTF-8 slicing after
  restart, missing artifacts, malformed queries, and linked-file
  refusal. Blood-owned overflow
  artifact creation remains part of the turn supervision port.
- The Git evidence lane passed three focused tests covering pinned
  and live Worktrees. The parent mounted the tools on the Full
  Access Worker dispatcher, where each call rechecks the current
  generation and Project authority. The rebuilt shared package
  passed the artifact and Toolkit Iroh scenarios together. A fake
  ACP Worker read Git status in its own Worktree and was refused
  access to the other Project. Pinned role bindings remain open.
- Workspace scan is live for Full Access Workers. The fake ACP
  scenario exercised raw line pagination, ls, find, grep and
  cross-Project refusal before Merge. All 536 Blood tests passed,
  and the rebuilt shared library passed both Toolkit Iroh and
  Code Mode artifact acceptance. Hashline reads, full Rust regex
  behavior and the remaining role bindings stay in the port map.

## Toolkit runtime and persistence

- The [wave briefs](briefs/toolkit-runtime/README.md) start from
  Toolkit commit `f3c59d10`. Four Pi DeepSeek lanes are dispatched
  for approvals, overflow publication, scoped Bash and CodeDB.
- Forge-backed `ba.py --rustc` emitted one approval mode predicate
  with zero blocked functions and diagnostics. The generated
  package and in-place predicate passed `blood check`.
- The scoped Bash lane reports five focused tests in an isolated
  package. Live launch remains open pending descriptor-pinned mounts,
  link preflight and approval integration. The current implementation
  uses path binds and does not yet implement saved Bash output.
- The overflow lane reports four focused publication tests. Full Access
  Worker Code Mode now stages successful oversized results in a
  receipt transaction and returns the artifact ID. The isolated Toolkit
  E2E passed. A fake ACP Worker published a 48,002-byte JSON result,
  and the Iroh reader returned its exact tail after restart. The
  persisted receipt matched the Worker Mission and attempt.
- The combined Bash and overflow tests passed all nine cases. At that
  point the shared native build was blocked by an in-progress CodeDB
  syntax error, so overflow E2E ran against an isolated build.
- The Code Mode decision route and lease retirement are wired into
  Iroh. Forge passed all 14 Host migration tests, and Blood passed
  `blood check` and all five focused approval service tests. The
  `toolkit_approvals.py` scenario used the migrated Rust schema with
  disposable seeded receipts and verified approval, conflicting replay,
  and pending lease retirement after restart. Live ticket creation,
  session grants and permission mode changes still need runtime wiring.
- CodeDB now has a closed operation registry, discovery metadata,
  bounded local-only arguments, grant and Git pin checks, and a backend
  interface. Its eight focused tests cover dispatch with a fake backend,
  pinned and live Worktrees, stale scope, foreign Projects and the
  unindexed response. The real scanner and its role bindings remain open.
- The integrated revision passed `fmt-check`, `build-host`, `blood check`
  and all 558 Blood tests. The rebuilt library passed `toolkit_approvals.py`,
  `toolkit_artifacts.py` and `plan_to_delivery.py --toolkits` over Iroh.
  Approval decisions preserved an inherited Rust receipt. Overflow
  publication rechecks Worker cancellation and generation under the
  write lock, and the Toolkit scenario verified the artifact after restart.

## Live Toolkit bindings

- The [wave briefs](briefs/toolkit-live/README.md) start from
  `48424b07` and prepare Bash confinement, saved Bash output, live
  approval admission and the scoped CodeDB scanner. The parent owns
  Worker grants, Iroh wiring and fake ACP acceptance.
- Forge-backed `ba.py --rustc` translated the Bash output ID validator
  with one generated body, zero blocked functions and no diagnostics.
  The generated package, in-place validator and shared service contracts
  passed `blood check`.
- Four Pi DeepSeek lanes were dispatched. The Full Access Worker CodeDB
  grant adapter checks the active attempt and authorized Project before
  resolving the Worktree. It passed `blood check` and awaits the scanner
  backend before the tool is advertised. The pinned bubblewrap launcher
  ran a local smoke command with a separate namespace.
- The wave skill and shared handoff now require a visible implementation
  draft in the target module before dispatch. The generator comparison
  covered 226 Bash ID inputs and all nine permission-mode pairs, and the
  proposed drafts may retain TODOs. Raw packages and reports stay in scratch.
- The CodeDB worker delivered the projection and bounded scanner protocol.
  The parent wired Full Access Worker dispatch and a packaged Bubblewrap
  launch with a read-only projection and private index directory. The real
  scanner smoke reached MCP startup inside the namespace, and all four
  focused backend tests passed in an isolated copy. Rust's separate
  seccomp syscall policy and the remaining pinned-role bindings are open.
- `plan_to_delivery.py --toolkits` passed over Iroh against the isolated
  library. Fake ACP queried a real symbol in the assigned Worktree and
  was refused a query against the other Project. The runtime returns
  scanner text in the Rust-compatible `text` field, and the scenario
  reached Merge and restart with the existing Toolkit checks.
- Live approval admission now stages the durable card, waits through an
  injected lifecycle, and checks cancellation and current generation before
  returning. Action identity includes Project and target, session grants are
  scoped to Mission/scope/session/mode/Project/target/action and cleared on
  mode change or recovery, and a switched mode is reported only after the
  Host authority persisted it. The decision now passes its SQLite
  transaction to `ApprovalAuthority.persist_mode`. A refusal rolls back
  both the authority write and the receipt. The receipt-only entry point
  refuses mode switches. All nine focused approval, admission and wire
  tests passed, including a refused authority that attempts a write and
  an invalid session action that leaves the ticket pending. The public
  route still needs the production mode authority and live waiters.
- Bash now verifies Worktree and cwd identities, rejects hard-linked
  files and mounts a sanitized read-only Git view. A launcher subprocess
  reopens only the selected descriptors for Bubblewrap while the Host's
  originals stay close-on-exec. All eight Bash tests passed, including
  real launches, isolated writes, Git status, timeout and cancellation.
  Worker dispatch still needs saved output and approval integration.
- The shared package passed `blood check` and all 569 Blood tests. The
  rebuilt shared library also passed `toolkit_approvals.py` and
  `plan_to_delivery.py --toolkits` over Iroh.
- The parent took over the saved Bash output lane. The Blood store now
  reserves a receipt in the shared schema, appends at the committed offset,
  caps the private spool at 2 MiB, and settles or recovers interrupted output.
  Replay requires the Host-issued scope and directory identities plus the
  original spool inode. `blood check` and the focused store test passed.
  The test covers reopen, changed cwd identity, interrupted output, and
  spool replacement refusal. Iroh startup now recovers pending Bash
  receipts before serving requests. The restart fixture verified that a
  valid receipt becomes interrupted, an uncommitted tail is removed, and
  committed output survives. The same restart discards a writing receipt
  whose spool is missing. The focused store test, Forge build, and full
  Toolkit Iroh scenario passed. Handling replaced spools during startup
  remains open.
- The Bash runner now streams command output to the saved receipt and
  keeps a separate bounded head-and-tail preview. All ten focused Bash
  launcher and spool tests passed. A real Bubblewrap command produced
  50,005 bytes across stdout and stderr, and the store returned the full
  stream while the preview retained its ending. The same test now feeds
  the saved stream into a second confined Bash command as read-only stdin,
  verifies the filter can see all 50,005 bytes, and rereads the original
  output ID afterward.
- Full Access Workers now dispatch scoped Bash commands and optional
  filters. The Host gives each script a run ID and assigns call ordinals
  independently of the helper's reused wire ID. The Toolkit Iroh E2E
  exercised two Bash calls in one fake ACP script, distinct output IDs,
  and filtering the first command. All 571 Blood tests passed at that point.
- Full Access Worker replay now accepts an output ID with an optional
  filter. The Host resolves the saved cwd under the current Worktree and
  matches receipt and directory identities before reading. The rebuilt
  library passed ten focused Bash tests and the Toolkit Iroh E2E. Fake ACP
  replayed from a later script in the same attempt, filtered the same
  output ID, and saw a refusal for both a cwd override and a different
  attempt. The other Bash roles and Restricted Worker approval remain open.
- The integrated milestone passed all 571 Blood tests. The rebuilt library
  passed both the approval and Bash recovery scenario and the full Toolkit
  Plan-to-Merge scenario over Iroh. Restricted Worker admission, production
  mode changes, Bash bindings for the remaining roles, and pinned-role
  CodeDB acceptance stay on the port map.

## Approval lifecycle and role bindings

- SQLite approval polling now stops when a turn is cancelled or its
  generation changes. The admission test cancels during polling and
  verifies that the pending card is retired and the script pause cleared.
- Mission permission-mode updates now invalidate session grants in the
  mode write transaction. Tests cover a same-mode write, a switch away
  and back, and isolation between Missions. `blood check` and all nine
  focused admission and permission tests passed.
- The rebuilt library passed the approval and Bash recovery Iroh
  scenario and `plan_to_delivery.py --restricted-single`. That scenario
  verifies the existing structured-edit consent and restart path. Bash
  admission for Restricted Workers and production mode-switch wiring
  remain open.

- The [Leader tools and subagent wave](briefs/leader-subagents/README.md)
  has four in-place starters and worker briefs. The starter package
  passed `blood check --all-errors`. The Plan Exploration fixture now
  has pending General and Explore acceptance checks through fake ACP
  and Iroh, including durable child receipts after restart. Worker
  implementation and integration are in progress.
  The journal lane passed six focused tests in an isolated package. The
  Host now calls child recovery during startup. The headless fixture
  seeds an abandoned running child and checks its interruption beside
  the retained terminal receipts. Shared checks are pending sibling lane
  integration. Recovery does not yet resume a child from a provider
  witness or create the replacement attempt.
  The dispatch lane passed twelve focused fake ACP tests in an isolated
  package. The shared library and Forge Iroh probe built, and
  `plan_exploration.py` passed with disposable data and fake ACP. It
  exercises Captain observation, General and Explore foreground
  dispatch, a pinned child read, denial of a foreign Project, completed
  receipts retained across restart and interruption of an abandoned
  receipt. The first Iroh run exposed Vibe's single-active-run rule.
  Captain now starts a separate Vibe adapter for each child. Background
  scheduling, child web fetch wiring, and Leader dispatch remain open.
  The coordination lane passed nine focused tests for status, messaging,
  work slice management, checklists and report replay with a fake
  checkpoint. Its Leader/Worker dispatch is still pending a Host
  worktree seal and takeover completion.
  The shared checkout passed `blood check --all-errors` and all 32
  combined journal, dispatch, observation and coordination tests.

- The [live runtime follow-up](briefs/leader-subagents/live-runtime.md)
  is in progress. The checkpoint starter passed its raw Git mode test.
  The background scheduler reads the current admitted Explore attempt
  from the durable journal. A scheduler that loses the claim no longer
  settles another scheduler's attempt. The shared package check and
  20 combined journal and dispatch tests passed, including duplicate
  scheduler and queue eligibility coverage. The Captain grant builder
  uses the saved Exploration commit after the provider turn returns.
  All five exploration pin tests passed, including reopening the saved
  commit after HEAD advances and refusing a missing object. Captain now
  restores and runs queued children on a dedicated Host thread.
  E2E Plan Exploration passed with a fake ACP child held until the
  Captain turn completed, duplicate submission returning the same child
  identity, a read of the saved pin, and the completed receipt retained
  over restart. The shared build, Forge Iroh probe build, and 28 focused
  journal, dispatch, job restore and Worker checkpoint tests passed.
  A separate startup test passed for retaining an admitted child of a
  completed Captain and interrupting the same child after it was claimed.
  Checkpoint snapshots have an immutable Git witness and preserve the
  detached worktree's HEAD and real index. Live Worker completion,
  Leader takeover, background dispatch for Leader, Explore web fetch,
  and provider-witness resume remain open.

- The Explore web fetch lane passed four focused tests in a disposable
  package. Foreground and background Captain paths now install the
  Explore dispatcher over the pinned Project tools. The expanded Iroh
  fixture uses a local web helper and checks clipping, full artifact
  readback, and the child, attempt and script recorded in its receipt.
  Fixture syntax and patch checks passed. Combined build and E2E are
  pending after the other runtime lanes release the shared build slot.
  The live Leader lane reported eight focused tests passing for role
  routing, stale turns, coordination and replay. The production
  takeover checkpoint now has its own layer, revalidating the live
  Leader and fenced takeover before saving a generation-specific Git
  witness. Shared checks and public takeover acceptance are pending.
  The shared package check passed after fixing error mapping in the
  takeover layer. The combined focused run passed 21 of 22 tests.
  The first Witness candidate observation test failed with a SQLite
  fixture error. The lane corrected the fixture and reported all eight
  witness recovery tests passing. A real provider proof adapter and
  the public recovery route are still open. Worker code adds the
  completion fence outside
  Bash and web dispatch. The delegated result could not be retrieved
  because T3 returned ENOSPC. Production verification is in progress.
  The shared library rebuilt, and the Plan Exploration Iroh scenario
  passed for both foreground and background web fetch, including public
  artifact readback and the persisted child, attempt and script binding.
  The first fixture runs exceeded the ten-second subscription wait.
  The combined exploration scenario now allows 35 seconds for the
  event without changing the Host's 30-second turn budget.
  The shared rerun passed all 22 focused tests after the witness
  fixture correction. The first Plan-to-Delivery toolkit run reached
  the Worker deadline before checkpoint. The runtime now checks each
  effect once at the outer call fence. Canonical edit and web
  assertions run on the desktop slice so the API slice has time for
  its remaining checks within the same deadline.
  Subsequent runs still found runtime timing gaps. The toolkit retry
  reached the Worker deadline during patch checks, so the fixture now
  runs hashline recovery and patch operations on the desktop slice
  as well. Restricted Single reached an expired patch consent after
  the preceding approvals. Its full run remains unverified.
  The Worker call fence now caches the completion lookup for one
  script and refreshes it immediately after `worker.complete`.
  The live generation check still runs on each call. The package check
  passed and the focused Worker test and Iroh rerun are in progress.
  The Worker provider loop now follows Rust's rolling 55-second idle
  timeout and 8,192-frame limit, with a bounded window for each script.
  Restricted Single passed over Iroh after a crash and Resume All,
  including fresh structured-edit, patch and Bash approvals through Merge.
  The toolkit run integrated all three slices and entered Verify before
  reaching the fixture's 45-second pipeline wait. The toolkit fixture now
  allows 100 seconds for Build and Verify together. The Host's Verify
  timeout is unchanged.
  The retained toolkit rerun passed with CodeDB enabled, including scoped
  Worker scripts, one completion report and Git witness, post-completion
  write refusal, candidate-pinned Verify, Merge and restart replay.
  The final shared package check and all 24 focused Worker, Leader,
  Explore and witness tests passed.
- The [workspace recovery wave](briefs/workspace-recovery/request-journal.md)
  starts from `aad4c269`. Four Pi DeepSeek lanes cover the shared request
  journal, Leader background authority, the subagent receipt transaction
  and Pi identity proof validation. Each starter is in its target
  module. The typed generator emitted the role-scoped Pi stamp helper
  with no blocked functions. No native Pi launch or recovery acceptance
  has been verified.
  The first headless Leader takeover test found that submitting a
  normal turn in Build returned `wrong_phase`. The admission fix stores
  the Build selected during submission and rechecks it before granting
  live tools. The next run also found that the first orchestration
  status read assumed the takeover table had been created. Status now
  handles a fresh store, and takeover publishes the diff from the sealed
  commit. Package check, all three focused Leader tests and the headless
  `--leader-takeover` scenario passed. The fixture checks populated
  observation, the frozen edit, exact replay and Integration. Live
  Leader edits through a takeover mount remain open.
  A cold Blood 0.0.23 build after clearing the global Blood cache
  measured 34 MiB after dependency fetch, 216 MiB after the package
  check, 825 MiB after the shared library build, and 1.3 GiB after 32
  focused tests passed. The rebuilt library also passed the Leader
  takeover Iroh scenario with no further change at that measurement
  precision. The previous cache held 61 GiB across 162 workspace
  buckets and the shared object store. A prune dry run would have
  reclaimed only 123.5 MiB.
  Build Leader admission now exposes `subagent.run` through the live
  coordinator. Background Explore reconstructs the Project pin from the
  saved Build graph when an older Mission member has no commit in its
  row. The headless takeover scenario passed with a fake background
  child completing after the Leader turn settled, reading the assigned
  pin and refusing a read of another Project. The Specify-phase
  subagent grant remains open. The final package check and all 37
  focused journal, background, receipt and proof tests passed,
  including retention of the admitted child of a completed Leader on
  startup. The Captain Plan Exploration Iroh regression passed with the
  shared scheduler.
  The shared workspace recovery wire validates and canonicalizes the
  target set. Recovery receipts commit with subagent replacement and
  preserve the old attempt identity. Pi proof validation has a typed
  resolver seam and deterministic tests. The production native Pi
  resolver, role callbacks, live workspace recovery route and successor
  wake remain open.
  The first four role briefs cover Captain, Leader, Worker and Verify.
  The in-place discovery starters use the Rust candidate queries and the
  shared journal tests passed all eight cases before callback integration.
  Verify now also evaluates parked and stale reviews and writes its receipt
  under the same writer transaction as the current-review check. The parked
  and stale selectors were exercised against the Rust SQL schema. The
  native Verify continuation and public Iroh integration remain open.
  The combined package compiled, and all four Captain callback tests
  passed. The first combined run had 15 passes and seven failures across
  Leader, Worker, and Verify. Onboarding and Subagent discovery starters
  were checked against the reference schema before their callback handoff.
  Onboarding covered six persisted states, including stopped sessions,
  a restart notice, a null recovery record and the fallback title.
  The Leader callback then passed five focused tests after its fixture
  was corrected. Onboarding now checks the saved session, effects and
  provider proof before committing blocked or stale receipts. Its native
  launch and seal capture remain open. Both Iroh workspace recovery routes
  use the SQLite composition for the six callback scopes. Assessment still
  needs its registered owner. The Subagent worker timed out and the parent
  corrected the remaining compiler errors. The Worker port replaced
  correlated Rust subqueries unsupported by bsqlite.
  The package check and all 30 focused recovery tests passed. The rebuilt
  Blood library passed the headless HTTP/Iroh comparison on a disposable
  reference database. It matched Onboarding discovery, the blocked Onboarding
  and stale Leader receipts, and the changed-target conflict. Restarted Iroh
  replayed the exact receipt with reordered targets. Production successor
  launch and wake remain open.
  The [Leader and Pi follow-up](briefs/leader-pi-runtime/pi-profile.md)
  prepares executable and model-profile identity resolution, the fenced
  takeover mount, and Specify-phase child pins. The typed model parser
  translated one function with zero blocked bodies. In-place starters
  passed the package check before dispatch. The headless fixture now
  exercises a Specify child and checks the committed Leader edit.
  Package check and all 37 focused tests passed. Both Rust reference
  binaries were rebuilt via Forge with two jobs after their temporary
  paths disappeared. The headless Leader takeover scenario passed over
  Iroh, including Specify Explore, a Full Access edit, mount refusal
  before admission and after completion, checkpoint replay and
  background Explore. The local Pi identity resolver was verified with
  synthetic executable, probe and credential fixtures. Native Pi launch,
  provider-witness resume, and Leader Ask for Approval writes remain open.
- Bash startup recovery now drops a writing receipt when its spool
  identity has changed. It preserves the replacement file. Lock or I/O
  failures remain recovery errors and preserve the receipt. `blood check`,
  both focused spool tests and the Iroh restart scenario passed, including
  the same-path replacement case. Orphan spool cleanup remains open.
- The Restricted Bash wave has an in-place action identity draft and a
  [worker brief](briefs/restricted-bash/README.md). `blood check` passed
  before dispatch. The headless fixture now expects one denied shell
  command and one explicitly approved command, and checks the Worktree
  before each decision. Runtime implementation and Iroh acceptance are
  pending.

## Parallel Host parity

- Specification reference inheritance, Verify CodeDB pinned to the delivery
  candidate, and retry of a failed Integration inherited from Rust have
  in-place implementation drafts. The three drafts passed `blood check`
  before dispatch. Pi DeepSeek is working on these lanes in parallel with
  Restricted Bash. Parent integration and headless acceptance are pending.
- The [Pi config ownership lane](briefs/parallel-host-parity/pi-config.md)
  now enforces Rust's effective owner, type, mode and size checks on the
  same descriptor used for reading. The parent integrated the Libc effect,
  ran `blood check` and the combined 20 focused tests, and passed
  `host_inspection.py` over Iroh. The latter checked public inventory for
  an owned profile, a group-writable profile and a symlinked profile.
- Restricted Bash now binds approvals to the Worktree and cwd identities,
  command, filter, output ID and timeout. It executes with the same pinned
  authorization used for admission. The parent repeated `blood check` and all
  17 focused tests on the isolated lane, rebuilt its library, and passed
  `plan_to_delivery.py --restricted-single` with fake ACP and disposable Git
  repositories. The first Full Access run timed out in the setup tool script
  before reaching Bash. A later run reached Bash and its second call ran
  out of the shared three-second script budget. Bash-enabled Worker grants
  now use the Rust shell default bounded by the remaining Worker turn.
  After rebuilding, `plan_to_delivery.py --restricted-single` and
  `plan_to_delivery.py --toolkits` both passed over Iroh. Full role timeout
  parity remains on the map.
- The [Skills catalog lane](briefs/parallel-host-parity/skills-catalog.md)
  has a checked in-place request validation draft for the public routes and
  has been dispatched.
- Specification inheritance passed 23 worker tests. The
  [plain-save parity brief](briefs/parallel-host-parity/specification-save-parity.md)
  now validates deliverables against the inherited reference snapshot, maps
  deliverable and check-snapshot refusals onto the Rust wire codes, and keeps
  legacy evidence-table compatibility. In an isolated package the five
  controls tests, nine validation tests, and `blood check` passed; parent
  Iroh acceptance remains pending.
- The multi-Project Verify reviewer now has a read-only CodeDB grant for
  the exact combined candidates. The worker passed 16 checks. The integrated
  fake ACP Toolkit scenario passed with the reviewer resolving a pinned
  symbol in both Projects. Single-Project reviewer binding is in progress
  separately.
- Legacy Integration retry passed a single-slice adoption test, including
  `legacy_integration_retry.py` over Iroh with the original attempt, one Git
  publication and exact replay after restart. A Build with additional deliverables
  requires preserving all siblings, so the current draft refuses it before
  adoption. The graph adoption worker owns the remaining behavior.
- The legacy-form Specification save now rejects unknown evidence, retains
  the immediate prior references, and returns typed snapshot errors.
  `blood check` and 19 focused tests passed. `specification_save.py` passed
  over Iroh, covering exact replay, historical evidence and explicit clearing.
  The canonical Rust editor request and Leader worktree capture are assigned
  in the [editor contract brief](briefs/parallel-host-parity/specification-editor-contract.md).
- Skills Catalog now serves list, query, source index and source detail over
  Iroh. The transport uses curl for one HTTPS exchange and passes the bearer
  header over stdin. `blood check`, all eight focused tests and
  `skills_catalog.py` passed with disposable upstream and secret-store
  commands. This covered enrollment, rate limits, restart and token refresh.
  The packaged wrapper includes curl and libsecret. Live upstream acceptance
  and the Project skill inventory remain open.
- Single-Project Verify now grants read-only CodeDB against the combined
  candidate selected by delivery. `blood check`, 15 focused Verify tests,
  and the focused Specify-to-Merge Iroh scenario passed. Fake ACP found a
  symbol added by the Worker while the registered checkout stayed at its
  earlier commit. The workspace diff dispatcher now falls through to the
  single-Project delivery snapshot when the workspace Build lookup misses.
- Code Mode deadline parity has a checked in-place policy draft and a
  [worker brief](briefs/parallel-host-parity/codemode-timeouts.md). It is
  in progress alongside canonical Specification and Integration adoption.
- Managed Skills compatibility is assigned in the [API brief](briefs/parallel-host-parity/skill-management.md).
  The canonical install path has a checked in-place draft.
- The broader `projects_parity.py` suite passed after correcting the
  Onboarding fixture to inspect the patch in `unstaged.entries`. Both Hosts
  stage the review with a temporary index, leaving the Worktree index empty.
- Legacy Integration retry now adopts the full eligible Rust Build, keeping
  dependency order, Project pins, terminal attempts and prior Integration
  receipts. `blood check` and the combined 24 focused tests passed. Both
  single-slice and two-Project `legacy_integration_retry.py` scenarios passed
  via Iroh, preserving the sibling receipt and commit and replaying after
  restart. Builds with active siblings still refuse adoption before writing.
- Plan and Mission composer permission preferences have checked starters and
  are assigned in the [Plan brief](briefs/parallel-host-parity/plan-permission.md)
  and [Mission brief](briefs/parallel-host-parity/mission-permission.md).
- Code Mode now accepts optional ACP script timeouts, including Rust's null
  default, and clamps them to the role and remaining Host turn budget.
  `blood check`, 19 focused tests and `plan_to_delivery.py --toolkits` passed.
  The headless Worker exercised a valid timeout and a negative timeout
  refusal. One earlier run stopped on a skill read `store_unavailable`.
  The retry passed with the same binary. Additional roles remain on the map.
- Managed Skills now accepts the Rust install and enablement request shapes,
  with one atomic install outcome deciding creation versus replay. The
  existing publish, revision-aware enablement and install alias remain
  supported. `blood check`, 17 focused tests, and both Catalog and Managed
  Skills Iroh scenarios passed with disposable sources. `plan_exploration.py`
  also passed with the existing install alias and legacy adoption. The list includes
  Blood revision and role fields alongside the Rust fields. Legacy records
  without readable skill files stay read-only, and live Project skill
  inventory remains open.
- Mission Explore Report attachment pins the completed Captain attempt in
  the same transaction as the limit check. Blood package check, four focused
  tests, and [HTTP/Iroh parity](../../apps/host-blood/tests/mission_explore_reports.py)
  passed on a disposable migrated database, including Project scope refusal,
  the eight-report limit and replay after a newer attempt and restart. The
  Rust Worker observation tooling that consumes these pins remains tracked
  in the Toolkit audit.
- Plan composer preference now reads and writes the shared Captain singleton
  through Iroh. `blood check`, four focused tests, and the Plan-only
  preference scenario passed against Rust HTTP and Blood Iroh, including
  strict input, exact repeat writes and restart persistence. Mission
  preference acceptance is still pending.
- Canonical Mission proposal approval and Leader retry enqueue the matching
  Specify kickoff and project its durable attempt through Mission detail.
  Approval replay checks the saved review before validating mutable inputs.
  Package check and 37 focused tests passed. The
  [headless acceptance](../../apps/host-blood/tests/mission_leader_approval.py)
  ran over separate Iroh processes and fake ACP. It verified approval, a
  failed kickoff, successful retry with a new attempt, stale refusal and both
  replays after restart. The full proposal evidence matrix remains open.
- Canonical Specification editor saves preserve Project appendices, inherit
  omitted Deliverables, and reject unknown evidence atomically. Leader
  promotion captures worktree check bytes from reserved Rust worktrees and
  verified Blood-native Specify drafts. Capture failure now settles the turn
  as failed without publishing a revision. `blood check`, 42 focused tests,
  and `specification_save.py` passed, including editor replay, exact snapshot
  bytes after restart and refusal of a missing Leader check.
- Mission composer permission writes now update the Mission override and
  the existing Build's mode atomically, and retire saved session grants.
  Mission detail and Worker admission read the effective mode. `blood check`,
  13 parent-run focused tests, and `permission_preferences.py` passed over
  Iroh. Live mode changes for pending approvals and active leases remain open.
- Single-Project Build preview and approval verify the captured draft check
  before freezing its digest. Verify runs the frozen bytes against the combined
  candidate and rejects a mismatched digest. Package check and 44 focused
  tests passed. `projects_parity.py --native-check` passed over Iroh using
  real Git, SQLite, the sandbox and fake ACP. It refused changed draft bytes
  before authorization and used the frozen snapshot after restart. The
  pinned-base Specify-to-Verify scenario also passed. The graph Build entry
  point remains open for this check source.

## Toolkit source audit

- Compared the Rust and Blood toolkit trees and production role dispatch.
  The [audit](TOOLKIT-PARITY.md) records contract differences, gaps in callable
  tools, and the scope of existing runtime evidence. Anchored read and
  `hashline_edit` are missing from Blood's callable surface. Full Toolkit
  parity stays open. No runtime verification was added in this audit.

## Toolkit workspace and tool requests

- Integrated [the Toolkit wave](briefs/workspace-hashline/README.md) through
  Worker dispatch. Anchored reads issue a session tag. Single-file hashline
  edits use that tag and persist only after a successful edit and, in Ask For
  Approval mode, a consumed approval. Worker skill list/name reads use the
  pinned revision, and Full Access Workers accept `script.manage` with the
  Project inferred from the grant.
- `blood check`, 102 focused tests, and the shared library build passed.
  `plan_to_delivery.py --toolkits` verified Full Access edit, invalid and
  stale tag refusals, canonical script status and pinned skill reads over
  Iroh. `--restricted-single` verified the file stays unchanged until the
  hashline approval, then covered merge after a crash and resume. Fixed a
  Specify promotion regression where a multi-Project pinned-base check kept
  the turn from settling. The [audit](TOOLKIT-PARITY.md) records remaining
  engine behavior and role gaps.

- The [Toolkit contracts wave](briefs/toolkit-contracts/README.md) added
  stale-anchor recovery, unseen-line and no-op diagnostics, canonical exact
  edits and canonical writes. `blood check`, 52 focused tests and the
  shared library build passed on the integrated source snapshot.
  `plan_to_delivery.py --toolkits` passed with canonical edit/write, an
  edit that followed a shifted anchor, and the third-repeat no-op message.
  `--restricted-single` passed with a no-op refusal before permission
  admission, exact approvals for valid edits and writes, crash recovery
  and Merge. Project selector parity and some unified diff tie-breaks
  remain open.

- The [canonical `apply_patch` lane](briefs/canonical-patch/apply-patch.md)
  added Rust request framing, add/update/move/delete, ordered partial effects
  and snapshot invalidation to Worker dispatch. `blood check`, 29 focused
  patch, write and permission tests, and the shared library build passed.
  `plan_to_delivery.py --toolkits` passed over Iroh with fake ACP, including
  diff headers and preservation of an earlier write after a later hunk
  failed. `plan_to_delivery.py --restricted-single` also passed and verified
  the canonical patch has no filesystem effect before consent. Repeated-line
  diff tie-breaks and patches above the diff matrix limit remain open.

- The [scan and discovery wave](briefs/scan-discovery/README.md) added
  active-grant Workspace declarations and moved live and pinned grep
  to the same bounded Unicode regex engine. Blood's existing Git tools
  advertise the required Project ID and callable JavaScript bindings.
  The pinned scan tests distinguish committed data from both newer HEAD
  and working-tree contents. `blood check`, 28 focused tests, and the
  shared library build passed. `plan_to_delivery.py --toolkits` passed
  over Iroh with fake ACP. It covered Worker schemas, grant filtering
  and inline-flag grep, and Verify's candidate read, ls, find and grep,
  refusal of foreign or ambiguous Projects, and withholding writes.
  Verify still uses its tool-free fallback when the CodeDB scanner is absent.
  Remaining regex parity
  cases include syntax the Rust parser rejects, engine size limits, Unicode
  table differences, and exact serialized-byte truncation.

- The [Workspace grant wave](briefs/workspace-grants/README.md) is verified.
  The checked starter covers shared Worker scan dispatch, single-Project
  selector matching, regex group-prefix validation, and a Verify scan
  catalog independent of CodeDB. Parent fixtures now exercise both scanner
  configurations, Restricted Worker reads, and canonical Project selectors.
  All four changes are wired into their Host entry points. Restricted
  admission checks a canonical mutation's selector before an approval
  can open, and preserves the previous request encoding when the
  selector is omitted. `blood check`, 88 focused tests, the CodeDB
  discovery JSON regression test, and the shared library build passed.
  `plan_to_delivery.py --toolkits` passed with CodeDB configured after
  fixing malformed JSON in its discovery schema. It also passed with
  `SAKTI_CODEDB_BIN` unset, with Verify scan active and CodeDB absent
  from the grant. `--restricted-single`
  passed with scan calls from fake ACP, scoped Project selectors,
  existing approval counts and crash, resume, and Merge coverage.
  Intermediate runs reported `required_skill_unavailable` before the
  reviewer opened and `integration_unavailable` on a slice before Verify.
  Both scenarios passed on fresh disposable databases without an
  integration or skill change.

- The [web fetch and Bash wave](briefs/web-and-bash/README.md) is
  verified. Four independent lanes cover the native web reader, the Blood
  web tool, Bash filter receipts, and Bash spool recovery. The starter
  Blood package passed `blood check`. The typed web limits port emitted
  two bodies with no TODOs and matched Rust on 64 deterministic samples.
  Parent fixtures cover web discovery, UTF-8 overflow publication,
  and Bash filter failure with replay of the retained output.
  The native helper passed eight Forge tests for framing, rendering,
  redirects, retry and timeout handling, compression, and private-address
  refusal. The helper binary and Iroh probe built successfully. The
  helper uses direct connections so each request uses the address checked
  by the Host's network policy. Blood dispatch advertises `web_fetch` to
  Workers when the helper is configured, with overflow scoped to the
  Worker turn and script. The integrated Blood package passed `blood check`,
  eleven focused tests and the shared library build. The Iroh
  `--toolkits` scenario passed with web discovery, UTF-8 clipping and
  public overflow readback. The Iroh `--restricted-single` scenario passed
  with web reads in the Restricted Worker and the existing approval and
  resume checks. Both scenarios used a configured fake web helper.
  The combined changes passed `blood check --all-errors` and 22 focused
  Blood tests. Bash now reaps an evicted spool after its receipt deletion
  commits, and startup removes orphaned output and reconciles interrupted
  writers. The test rerun corrected the orphan filename suffix and
  synchronized the filter fixtures' permission mode with the persisted mode.
  Both Iroh scenarios passed again after rebuilding the combined changes.
  The Nix package derivation evaluated successfully.
  Rust's run-long writer lock, settled spool permissions, and explicit
  capture-failure status remain open.

- The [Code Mode durability wave](briefs/codemode-durability/README.md)
  is verified for the integrated Blood Host flows. Scripts now admit a
  scoped receipt before helper launch. Terminal settlement, successful
  store deltas, and final-result overflow publication share a writer
  transaction. Startup closes stale approval leases and running script
  receipts. The provider bridge clamps requested deadlines against role
  limits and the remaining monotonic turn budget. The `ba.py --rustc`
  draft emitted one deadline body with zero TODOs. Numeric ABI verification
  skipped its optional argument. `blood check --all-errors`, 46 focused
  Blood tests, the shared library build, 11 helper tests, the helper build,
  and the Forge Iroh probe build passed.
  Iroh `--toolkits` passed with fake ACP, including same-attempt store
  readback, failed-write rollback, cross-attempt isolation, overflow
  readback and a seeded running receipt interrupted on restart. Iroh
  `--restricted-single` passed with store readback, approvals, crash
  recovery, resumption and Merge. The first combined fixture exhausted
  the Worker turn budget. Grouping tool calls and distributing the Bash
  and CodeDB checks across the existing Worker attempts resolved it
  within the same deadline. Blood currently identifies Worker turns by
  attempt and Verify turns by Build. Rust's operation and review binding,
  streamed console and paused-line receipts, artifact cleanup after an
  interrupted write, and assessment and subagent runtime integration
  remain open.
