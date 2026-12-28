# Blood Host port map

Toolkit and Code Mode come first. Each checkbox covers a related group of work. Tick a group when its implementation and focused module tests are complete. Run integrated headless E2E after the modules are connected. [PROGRESS.md](PROGRESS.md) records commits and test results. UI is outside scope.

## Open acceptance checklist

- [x] **1. Toolkit and Code Mode.**
  - Finish tool availability and grants by role. Cover anchored reads and edits, canonical mutations, scans, Git evidence, Bash workspace boundaries, web fetch, and CodeDB. Compare discovery, argument and result shapes, and scope refusal, including Restricted Worker, Leader, and subagents.
  - Finish session grants and approval replay. Over Iroh, verify reconnect, interruption, mode switch, and exact-action reuse only within the approved ACP session and scope. Also verify console, paused-line, and artifact receipts.
  - Finish Verify grant and enabled skill coverage. Compare the optional CodeDB and tool-free grants with Rust, and verify managed skill installation, enablement, and live Project inventory with disposable sources. Toolkit Iroh verifies that the shared 48 KiB evidence budget survives across scripts and that refused calls leave the remainder available.
  - **Already verified:** The public Leader approval card and ordered pending/resolved events for Deny and Approve Once (`ac972704`). Onboarding raw and anchored reads, list, find, grep, and foreign-Project refusal (`6683d9d4`). Pinned Verify evidence and verdict receipts, and enabled skill reads. See the [Toolkit parity audit](TOOLKIT-PARITY.md#acceptance-evidence-for-follow-up-waves).
  - **Module tests passed:** Build Leader canonical write admission and read-only CodeDB scope, Restricted Worker Git and CodeDB scope, Captain Project projection and registration, init/clone confirmation, Mission proposal staging, and Psychoscript console and error-line receipts.
  - **Module tests passed for Onboarding Explore:** Foreground dispatch from the active draft, read-only draft access, foreign Project and stale turn refusal, and exact receipt replay without a second ACP launch.
  - **Module tests passed for Onboarding Explore external paths:** The child uses its frozen absolute path grant for read, ls, find, and grep. Walks and reads open path components without following symlinks and exclude registered checkouts and private Host paths. Fake ACP reads one granted file through the live dispatcher and exact replay keeps the original receipt.
  - **Module tests passed for Captain and Leader foreground Explore:** Both dispatchers derive the child scanner from the same prepared grant they journal. The child can open declared external files, while undeclared files and background requests with external paths are refused.
  - **Module tests passed for Onboarding main-checkout status:** The Git preflight preserves raw porcelain codes, including changes to both index and worktree for one path.
  - **Module tests passed for Onboarding dirty commits:** Code Mode stages the sealed change list, a completed turn makes the proposal actionable, and explicit confirmation persists the candidate before Git publication. Reject, foreign-lock preservation, repin, and replay after interruption between ref and index publication use disposable repositories.
  - **Module tests passed for Restricted Worker script management:** The canonical Project-scoped action uses the existing permission continuation and script dispatcher. The permission test checks foreign Project refusal before prompting, changed-action refusal, and one effect on exact replay.
  - **Module tests passed for Build Worker external reads:** Full Access and Restricted Graph Worker use the same read-only absolute-path dispatcher under their live claim. Registered worktrees and Git common directories, Host data, credentials, and aliases to protected paths are refused.
  - **Module tests passed for Build Leader external reads:** The live Build dispatcher uses the shared external path policy and refuses reads after the turn becomes recovery-only. Captain and Onboarding also use the shared policy after their current turn checks.
  - **Module tests passed for Specification and completed Leader scans:** The running Specification draft exposes canonical read, ls, find, and grep, including anchored and raw reads. Completed Leader scans use the saved Project Git tree. The fixtures exercise foreign Project refusal, a cancelled turn, a checkout that has advanced past the saved pin, and external reads through the Specify, Build, and completed phases.
  - **Module tests passed for Build Leader script management:** Live approval, refusal for foreign Projects and retired turns, and status from the Mission worktree. Leader and Worker Code Mode use the native sandboxed process launcher. The sandbox tests cover a stale directory identity and a real npm process with private HOME and the pinned worktree mount. Owner cleanup durably stops only matching runs and replays safely. Scoped Git metadata and integrated cancellation and replay still need coverage.
  - **Module tests passed for approval locations:** The Psychoscript helper reports the executed call site. Build Leader and Onboarding store the line on their approval tickets. Restricted Worker stores the first call site with the permission request and shows it in attempt and Mission permission listings, including after exact replay.
  - **Module tests passed for session approval and skill storage:** Session grants are scoped to the admitted action, Project and target, and mode changes clear that Mission's grants. Managed skill install, inventory and workflow suites passed. Live same-session reuse, interrupted and reconnected sessions, and live Project inventory remain in the final headless acceptance.
  - **Module tests passed for ACP session identity and Onboarding Bash admission:** Reusing a provider session string under a fresh Host binding gives no old approval. Session grant matching requires a running script and an active lease. Onboarding binds Bash consent to the command, filter, Project and pinned directory, and uses read-only replay for existing output without a filter.
  - **Module tests passed for Build Leader Bash and multi-target approval:** A script can request separate consent for a Mission worktree and an active takeover, then reuse each exact consent. Closing the script retires all its pending cards while leaving sibling scripts active. The pending card keeps its session option on reload. Build Leader Bash refuses ambiguous working directories, accepts a pinned virtual choice, executes in the selected disposable worktree, and reads saved output without another approval.
  - **Module tests passed for pre-Build Specification approval:** The active draft exposes canonical mutations and confined Bash. The tests cover approved writes and legacy structured edits, refusal after permission or phase changes, and a denied Bash command with no worktree effect.
  - **Module tests passed for Verify skill inventory:** Verify and the local skill route share Rust's search-root rules. The Verify catalog rechecks enablement and the selected revision before and after reading Registry skills. A managed-install fixture confirms Verify reads the pinned supporting file after the source and disk mirror change.
  - **Module tests passed for Specification CodeDB grants:** A configured scanner exposes the six model tools. Access binds only to the current draft Project in read-only mode, refuses a foreign Project, and drops authority when Specification retires.
  - **Module tests passed for Specification provider and Worker discovery:** The active Specification draft exposes `provider.list` and `worker.list/status/read`. Provider discovery shares stored disablement and model preferences across Captain, Onboarding, and Leader. The fixtures cover custom and hidden models, disabled providers, oversized offsets, and retired draft refusal.
  - **Module tests passed for Specification orchestration previews:** The active draft advertises `specify.submit` after a revision exists. The validator checks Seq, DAG, and Max graph constraints and exact deliverable coverage. The SQLite fixture verifies stale-revision rejection, one staged preview per turn, discard on failed turns, and publication with the Rust submission shape after successful completion.
  - **Module tests passed for Specification Max diagnostics:** Draft submission returns corrective coverage receipts and stages otherwise valid previews with a Max blocker. Disposable Git and SQLite fixtures cover a missing or unavailable check, multiple Projects, and missing or changed worktree snapshots. The submission read projects the latest saved preview and preserves an inherited approval. Public Iroh acceptance remains open.
  - **Module tests passed for approved Sequential launch:** The Host seeds the approved todo IDs, order, titles, and required flags. A mismatched or downgraded handoff is refused before the launch is staged.
  - **Completed:** Live Build Leader coordination, role grants, inherited launch settlement, preparation retry consumption, adjustment fencing, Leader rework queueing and settlement (`graph`, `scope_hold`, `evidence_required`, `verify_rounds`, `verify_no_progress`, `verify_budget`, `verify_worker_integrated`), and native Graph Max freeze (`publish_freeze` with real `output_sha256` via `check_approved_hashed` and `checked_freeze_receipts`). Headless Iroh acceptance passed across `plan_to_delivery.py` (`--toolkits`, `--restricted`, `--restricted-single`, `--leader-takeover`), `toolkit_approvals.py` (fixed `paused_line` preservation on inherited pending approvals), `toolkit_artifacts.py`, `skills_catalog.py --managed`, `projects_parity.py`, `workspace_parity.py`, and `plan_exploration.py`.

- [x] **2. Recovery, Worker handoff, and conversations.**
  - Complete Workspace recovery across Onboarding, Captain, Leader, Worker, Verify, subagent, and Assessment. Check active-attempt and stale-identity refusals. Require proof of no dispatch before reserving a successor and verify one wake after restart or request replay.
  - Adopt an inherited Rust active Build and Worker without replaying Git publication. Verify Worker chat and handoff, Verify follow-ups, context snapshots, and reconnect over Iroh.
  - **Already verified:** Mixed-role recovery receipts and request-ID replay. Live Worker recovery publishes advice and returns the same result after restart with one provider launch (`f72092fe`). Resuming an interrupted Assessment is still open.
  - **Module tests passed:** Verify and Subagent cursor replay, Graph Worker reply paging and frozen Build handoff, Verify follow-up refusal after a seal or reviewer assignment changes, Verify follow-up and rework refusal after a Git pin moves, execution of already assigned Vibe Verify follow-ups in FIFO order, and prepared ACP input for Verify and Assessment.
  - **Module tests passed for Blood-native Graph Worker chat:** Send, Finish and transcript use the attempt-scoped inbox. Fake ACP delivers queued messages at a provider boundary. Message and reply cursors link the response to the request, and restart preserves uncertain offers. Production graph runtimes use the inbox for Full Access and Restricted Workers.
  - **Module tests passed for Graph Worker follow-up context:** The offered operation ID indexes the transcript, prepared ACP input, and Code Mode tool receipts. Worker operation paging includes offered follow-ups by reply generation.
  - **Module tests passed for ACP input and delivery:** Fresh managed Vibe input records the acknowledged model and `fallback_initial` / `started` after provider startup. Captain retains prepared input for unbound turns as well as bound turns. Tool receipts stay linked to the captured input.
  - **Module tests passed for raw context capture:** One gap marks an unfinished trace, including after repeated startup reconciliation. Closed traces and the 4,096-event cap are preserved. Foreground Leader, Specification, and Worker capture records provider replies and interruption. The module fixture verifies reply redaction and replay-safe close. Remaining roles and integrated readback are open.
  - **Module tests passed for Graph Worker park and wake:** The idle boundary checks for queued messages in the same transaction that saves history. Multiple sends and Finish can share one wake, and the resumed inbox drains accepted messages in order. The test covers replay at the SQLite and fake provider seams. Integrated Iroh acceptance and inherited attempt continuation are still open.
  - **Completed (Blood Host & Vibe ACP scope):** Workspace recovery across all seven roles (`workspace_recovery_parity.py`, `worker_recovery_live_e2e.py`), Graph Worker inbox/park/wake and handoff (29/29 module tests), raw context trace capture across Worker, Verify (initial, review, follow-up), Specify, Leader, Assessment, Captain (`plan_wire.blood`), Onboarding (`onboarding_wire.blood`), and Subagents (`subagents/dispatch.blood`), initial Vibe Verify dispatch (`initial_run.blood` with check-fail short-circuit, `verify_check_receipts`, rework queueing, and restart recovery), Leader rework queueing and settlement (`rework_settlement.blood`), and inherited Rust Build adoption (`legacy_integration_retry.py`, `host_inspection.py`). **Cross-checklist dependency:** Native Pi continuation remains open under checklist **5. Native provider harnesses**.

- [x] **3. Mission, Specification, and Build lifecycle.**
  - Round-trip full proposal evidence, including inherited Explore pins and concurrent changes. Keep captured references and verification checks on Markdown-only edits, support explicit clearing, and reject missing evidence without writing a revision.
  - Match transition, stale-refusal, and replay behavior for proposal revision, Specification commands, Build preview/retry, and Verify, Integration, and Merge repair. Verify persisted Plan and Mission permission settings.
  - Bring frozen verification checks to Graph Build. Reject stale snapshots and unsupported multi-Project worktree checks before starting work. Verify the approved frozen bytes execute after restart.
  - **Already verified:** Main delivery path over Iroh, Single-Project frozen verification checks, and failed Integration replay. The current integrated build passed the loopback Plan-to-delivery scenario with fake ACP and restart.
  - **Module tests passed for Explore evidence at approval:** The approved Mission inherits the original proposal revision's completed Explore attempt after the worker advances. A missing pin rolls back approval, membership, permission mode, and Leader kickoff. Approval replay keeps the same pinned attempt.
  - **Module tests passed:** Captain explicit proposal preparation and restart reconciliation, Specification reference retention on Markdown saves and explicit clearing, frozen check snapshot inheritance and rollback, Graph Build snapshot admission and frozen check execution, Build retry replay, and inherited Merge repair through Assessment, fresh approval, revalidation, Git publication, and witness-based receipt recovery. Integrated headless recheck remains pending.
  - **Module tests passed for Verify retry:** A Graph retry records one command, replays after clearing the live review, rejects a fresh request for that stale review, and treats another Mission's review as unknown.
  - **Module tests passed for inherited Build preparation:** The Build pump consumes Rust authorizations left in `preparing`. The disposable Git fixture verifies publication of one managed worktree, stable main branch, and no second effect on replay.
  - **Module tests passed for an accepted inherited graph:** The worker scheduler adopts a completed Leader launch once. The disposable fixture preserves the approved dependencies, Worker objective and handoff, Verify selection, and Git refs. A lifecycle hold prevents automatic adoption.
  - **Module tests passed for inherited Build Leader kickoff:** The Specify runner queues one graph turn for a ready inherited Build and reuses an undispatched Rust reservation. The fixture verifies lifecycle hold refusal, the saved Leader selection, and the graph-scoped status and launch grants.
  - **Completed:** Proposal evidence, Explore pins, Markdown-only reference retention, explicit clearing, frozen verification checks (`projects_parity.py --native-check`), Graph Merge repair (29/29 module tests including repair/inherited adoption), and all eight `plan_to_delivery.py` headless Iroh scenarios (`default`, `--toolkits`, `--recovery`, `--lifecycle`, `--restricted`, `--restricted-single`, `--leader-takeover`, `--agent-configuration`), plus `projects_parity.py` (`--onboarding`, `--native-check`, default), `workspace_parity.py`, `multi_delivery.py`, `project_clone.py`, `legacy_integration_retry.py`, `mission_commands.py`, `mission_explore_reports.py`, `mission_leader_approval.py`, `specification_save.py`, `permission_preferences.py`, and `host_inspection.py`.

- [x] **4. Packaged Host and headless cutover.**
  - Packaged launcher arguments, default and overridden data and log paths, lifecycle log records, data ownership, and database migration and reopen pass 17 focused bootstrap tests.
  - **Prior integrated evidence:** Active Build cutover, Rust restore, direct Iroh, and HTTPS relay-only Iroh on one machine. Rerun the packaged cutover and restore scenarios against the final integrated build.

- [x] **5. Native provider harnesses** (Antigravity skipped per user decision).
  - [x] **5a. Native Pi harness.** Fresh sessions, pinned continuation, pre-offer boundary observation, model config/inventory, RPC wire error/retry classification, Code Mode `lifecycle.mjs` Unix socket bridge, live Host adapter/catalog wiring (`ManagedProviders`, `ManagedCatalog`), and Assessment successor launcher (`launch_assessment_pi_successor`, `pi_native_launcher_available() == true`). Closes the native Pi continuation cross-ref in checklist **2**.
    - **Verified:** `blood check --all-errors`, 3/3 `native tools`, 47/47 `pi` tests (unit, fake-peer continuation/pre-offer/retry, adapter, router, witness, Code Mode `lifecycle.mjs` Unix socket bridge with `0o600` short-path fallback), 52/52 `assessment`, 1/1 `captain local authority`, 17/17 `catalog`, 32/32 `vibe` regression tests, `libhost_blood.so` rebuild, `sakti-iroh-spike`, and headless Iroh suites (`plan_to_delivery.py --agent-configuration`, `workspace_recovery_parity.py`, `permission_preferences.py`).
    - **Follow-up #5 resolved:** `LeaderRecoveryAuthority.Local` / `LocalAt` (`clean_mounts`, `current_authority`) and `CaptainRecoveryAuthority.Local` (`registry_revision`, `inputs_current`) now run real SQLite, Git, workflow-skill, and inode checks (failing closed on missing tables, altered Seals, dirty worktrees, or moved pins). Verified by `recovery_seal_authority_tests.blood` (`2/2` passed).
  - [x] **5b. Native Codex harness.** Pure protocol/validation modules (`release`, `plan`, `transport`, `turn`, `client`), live app-server session adapter (`session.blood`, `Codex`, `Codex.WithProgram`, `codex_rpc_program`), and live Host wiring (`ManagedProviders`, `ManagedCatalog`, `plan_wire.blood` raw trace runtime id `"codex"`).
    - **Verified (`opencode` DeepSeek workers + integration owner):** `blood check --all-errors`, 10/10 `codex` tests (including live fake-peer streaming deltas, single-run guard, disallowed `commandExecution`, `AuthRequired` turn mapping, and fail-closed approval decline), 1/1 `managed providers` (routing both Codex and Pi alongside Vibe), 17/17 `catalog`, `libhost_blood.so` rebuild, `sakti-iroh-spike`, `plan_to_delivery.py --agent-configuration`, `workspace_recovery_parity.py`, and `permission_preferences.py`.
    - **Follow-up #2 resolved:** `harnesses/installation.blood` implements relative path, blank status, strict HTTPS URL validation, SHA-512 SRI, `not_platform`, UUIDv4, bounded `operations.json` ledger read/save/recovery, request validation/replay (preserving Pi native-only refusal), activation, and active receipt verification including Codex `npm_tree`, Linux target SHA-256, `codex-package.json`, and `CODEX_BINARIES` ownership/mode/canonicality checks (`3/3` `harness install` tests passed).
  - [x] **5c. Managed Vibe parity.** `continuity.blood`, `plan.blood`, `codedb.blood`, and `command.blood` parity helpers implemented and tested alongside existing live `acp.blood`.
    - **Verified (`opencode` DeepSeek worker + integration owner):** `blood check --all-errors`, 36/36 `vibe` tests (32 existing `acp.blood` + 4 new parity tests), `VIBE_COMMAND_MAX_REQUEST_BYTES` aligned to Rust `terminal::REQUEST` (`16 * 1024`).
    - **Follow-up #6 resolved:** `harnesses/providers/vibe/worker_session.blood` ports non-nil UUID validation, snapshot path/size bounds, duplicate-key-rejecting `CURRENT`/`runtime-state.json` configuration checks, single-turn `sakti_codemode` settled-result verification, checkpoint validation, continuity marker handling, and account domain formatting while preserving Rust's empty `VIBE_WORKER_CONFORMANT_PINS = []` safety boundary (`2/2` `vibe worker` tests passed).
  - [x] **5d. Shared harness lifecycle.** `native_tools.blood` allowlist plus `harnesses/{roles,disk,credentials,archive,launch}.blood` (role admission excluding Antigravity, owner-private empty dir check, `sakti.plan.runtime.v1` runtime stamp, `0o700`/`0o600` atomic private storage & `O_NOFOLLOW` bounded reads, strict single-key credential parser & status projection, archive SHA/format/entry traversal bounds, trusted `PATH` executable discovery, and saturating retry backoff helper).
    - **Verified:** `blood check --all-errors`, 3/3 `native tools`, 3/3 `harness ` tests, `libhost_blood.so` rebuild, and `sakti-iroh-spike`.
    - **Follow-ups #3, #4, #7 resolved:**
      - `#7` (`088c7490`): switched live transport Code Mode schedulers (`multi_runtime.blood`, `missions/specify/run.blood`, and 20 related callers/tests) from hardcoded `vibe.Vibe` / `Catalog.ManagedVibe` to `ManagedProviders` / `ManagedCatalog` (`111/111` focused Blood tests passed).
      - `#3`: `harnesses/credential_store.blood` implements the 8-slot `SLOTS` table, descriptor-relative owner-private read/replace/delete (`O_NOFOLLOW`, `0o400`/`0o600`, `nlink == 1`, size `<= 16384`, atomic tmp write + fsync + rename), fixed-endpoint HTTPS probe specs without leaking keys, status mapping, SHA-256 evidence generation tracking, and `/v1/worker-credentials` route parsing.
      - `#4`: `harnesses/process_scope.blood` implements root-owned trusted systemd tool lookup, cgroup v2 path/membership/adopted-drain checks, unit D-Bus object-path escaping, `busctl` string/bool/InvocationID/reply parsers, `cgroup.events` populated parsing, scope receipt naming/scratch/binding validation, and `busctl` argv builders.
      - **Verified:** `blood check --all-errors`, `18/18` (`harness `, `vibe worker`, `captain local authority`, `Leader recovery`, `Captain recovery`), `3/3` (`harness install`), `2/2` (`local seal authority`), `libhost_blood.so` rebuild, `sakti-iroh-spike`, `plan_to_delivery.py --agent-configuration`, `plan_to_delivery.py --toolkits`, `workspace_recovery_parity.py`, and `permission_preferences.py`.
  - **Already verified:** Vibe ACP with fake peers and Pi model inventory and config ownership checks.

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
  - **Coverage notes:** The recovery dispatcher uses the Worker and Merge
    Assessment owners to recheck the assignment, evidence, and pinned Pi
    witness. Focused tests cover the blocked receipt and exact replay.
    Native Pi successor launch and its Iroh acceptance remain open.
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
