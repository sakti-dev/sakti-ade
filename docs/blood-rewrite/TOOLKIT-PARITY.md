# Host Toolkit parity audit

Baseline `2b1e376b`. This is a source comparison of the Rust toolkit tree,
the Blood toolkit tree, and their production callers. A matching filename,
an allowlist entry, or an HTTP/Iroh endpoint for similar data does not prove
that an ACP caller can use the same tool. Earlier headless runs are evidence
only for the operations and roles they exercised. This audit ran no new
runtime tests.

## Verified behavior and remaining acceptance

| Area | Verified behavior | Remaining acceptance |
| --- | --- | --- |
| Git evidence | Status, diff, log, show and branches are implemented. Focused tests cover dirty Worktrees, pinned commits, output bounds and Project refusal. Full Access Worker status and cross-Project refusal passed over Iroh. | Compare reply and argument differences against concrete Rust examples. Check each additional role only where its Rust grant exposes Git evidence. |
| Artifact and spool recovery | Artifact reads and committed overflow readback passed after restart. Explicit rollback removes staged artifact files. Bash spool startup recovery removes orphan spools and reconciles interrupted writers. | Establish whether a process death between overflow file publication and SQLite commit leaves an orphan and whether the Rust-equivalent lifecycle can remove it safely. |
| Code Mode discovery | Tool selection follows the active grant. A live Worker searched its grant, used `tool_call`, and was refused access to an ungranted Specify tool. Focused tests cover schema rendering, ordering and alias collisions. | Compare concrete schema and namespace metadata on the remaining live role grants. |

Use these results and [PROGRESS.md](PROGRESS.md) before scheduling work
from the baseline audit below.

### Acceptance evidence for follow-up waves

The live Worker `script.manage` namespace fallback passed
`plan_to_delivery.py --toolkits`. The Git attribute-source correction
passed the focused live diff and pinned show fixture.
The public artifact harness now verifies that Iroh startup removes the
unreceipted final and staging files while retaining committed and
unrelated files. Five focused reconciliation tests include the live
publisher transaction exclusion.

| Behavior | Evidence already recorded | Exact follow-up |
| --- | --- | --- |
| Git evidence on Full Access Worker | [Focused Git evidence tests](../../apps/host-blood/src/toolkits/workspace/__test__/git_evidence_tests.blood) check pinned versus dirty checkout, Project refusal, and the diff/show output cap. [Toolkit Iroh scenario](../../apps/host-blood/tests/plan_to_delivery.py) calls `git.status` via fake ACP in the granted Worktree and refuses a foreign Project. | To reproduce the current diff gap, add an uncommitted `*.txt binary` attribute while HEAD has no such rule, then diff a changed text file. Rust's HEAD attribute source yields a textual patch. The candidate Blood fix also pins the attribute source for `git.show`. Run the new fixture before closing. Other roles need a specific Rust grant and a role-specific test. |
| Committed overflow artifact readback | [Artifact Iroh harness](../../apps/host-blood/tests/toolkit_artifacts.py) covers reopen, UTF-8 slicing, invalid IDs and linked-file refusal. [Publisher tests](../../apps/host-blood/src/toolkits/codemode/__test__/artifact_publish_tests.blood) cover committed readback and explicit rollback. | A process exit before the transaction commits can leave file publication ahead of its receipt. Establish reference behavior and use a disposable startup fixture containing a committed artifact, a file without a receipt, and an unrelated file. |
| Bash spool crash recovery | Commit `bda50a24`. [Bash output tests](../../apps/host-blood/src/toolkits/codemode/__test__/bash_output_tests.blood) cover committed eviction, rollback preservation, interrupted prefix and orphan spool removal. | Reuse these checks if the spool mechanism changes. Overflow artifacts use separate files and receipts. |
| Bash writer lease | [Bash output tests](../../apps/host-blood/src/toolkits/codemode/__test__/bash_output_tests.blood) cover lease exclusion between chunks, recovery after close, eviction under contention, and settlement retry. The [Toolkit Iroh scenario](../../apps/host-blood/tests/plan_to_delivery.py) covers saved output, filtering, replay, and mode `0400`. | Inject a stdout read error directly. Verify descriptor-pinned Worktree admission and the sanitized Git view independently. |
| Code Mode Worker discovery and alias validation | [Toolkit Iroh scenario](../../apps/host-blood/tests/plan_to_delivery.py) covers granted schema visibility, tool invocation and out-of-grant refusal. Commit `b4a03874` adds [collision coverage](../../apps/host-blood/src/toolkits/codemode/__test__/discovery_tests.blood) for synthesized declarations mapping to the same JavaScript global. | Name the specific namespace, role, and Rust response field before changing discovery. Reuse the grant and collision checks as regressions. |
| Live Build Leader discovery | [Leader takeover Iroh scenario](../../apps/host-blood/tests/plan_to_delivery.py) checks the `orchestration.status`, `worker.message`, and `work_slice.manage` declarations. [Focused discovery tests](../../apps/host-blood/src/toolkits/codemode/__test__/leader_documents_tests.blood) verify the schemas and exclusion outside the grant. | Verify the remaining role-specific declarations and namespace fields individually. |
| Canonical Worker patch | Commit `b4a03874`. The Toolkit Iroh case asserts the exact repeated-line diff on a move, and the focused fixture retains two hunks in 2,200 lines above the old matrix budget. | Check the bounded fallback and additional Rust role bindings separately. |
| Worker and Build Leader script management | [Worker permission tests](../../apps/host-blood/src/workers/__test__/permission_dispatch_tests.blood) cover Project-scoped script IDs, altered-action refusal, and one effect on exact replay. [Leader admission tests](../../apps/host-blood/src/missions/specify/__test__/leader_write_admission_tests.blood) cover the live grant, approval denial, and Mission worktree status. Both use a [sandboxed native launcher](../../apps/host-blood/iroh/src/script_process.rs). | Verify integrated ACP/Iroh approval and replay. Compare Git metadata visible inside the sandbox and tie running children to cancellation. |
| Onboarding Code Mode provider calls | Commit `8d450dcc`. [Onboarding Iroh scenario](../../apps/host-blood/tests/projects_parity.py) exercises discovery, stale binding rejection, managed review, web overflow after reopen and legacy timeout cleanup. | Extend specific Rust-granted tools separately from ACP bring-up. |

## Workspace tools

| Rust surface | Blood implementation and dispatch | Gap to close |
| --- | --- | --- |
| `read` with paging and `raw` or `anchored` | [Worker scan adapter](../../apps/host-blood/src/transport/worker_scan.blood) handles paging and raw reads. [Files](../../apps/host-blood/src/toolkits/workspace/files.blood) has a separate bounded `workspace.read_text` service. | [Rust scan](../../apps/host/src/toolkits/workspace/scan.rs) can return tag and anchored content associated with the edit store. Blood rejects explicit `anchored` and does not emit those fields when the format is omitted. |
| `hashline_edit` | The name appears in [permission policy](../../apps/host-blood/src/workers/permission_policy.blood). The [Worker dispatcher](../../apps/host-blood/src/transport/worker_toolkit.blood) does not bind it. | Port the paired anchored read and edit flow in [Rust fs](../../apps/host/src/toolkits/workspace/fs.rs) and [hashline-edit](../../crates/hashline-edit/src/lib.rs). Match tag validation, stale-file refusal, edit result fields and updated excerpt. |
| `edit`, `write` | `workspace.edit_text` applies exact text spans, and `workspace.write_text` takes `project`, `path`, `text` and optional `previous`. | Rust tools accept the forms in the [catalog](../../apps/host/src/toolkits/codemode/catalog.rs), including `content` for `write`, and expose edit diff and changed-line metadata. Check all-or-nothing writes, aliases, ambiguity and limits. |
| `apply_patch` | [Canonical patch](../../apps/host-blood/src/toolkits/workspace/canonical_patch.blood) serves Full Access and Restricted Workers. It takes Rust's `input` and returns the added, modified and deleted lists, diff and truncation flag. Focused tests cover ordered partial effects and snapshot invalidation. | Match Rust's diff tie-breaks for repeated lines and output above the Blood diff matrix budget. Check other Rust role bindings. [Rust patch](../../apps/host/src/toolkits/workspace/apply_patch.rs) |
| `ls`, `find`, `grep` | Full Access and Restricted Workers use [live scan](../../apps/host-blood/src/toolkits/workspace/scan.blood). Verify uses [pinned scan](../../apps/host-blood/src/toolkits/workspace/pinned_scan.blood) even when CodeDB is absent. Both share the bounded Unicode matcher and reject Rust-incompatible lookaround and numeric backreferences. | Compare engine ceilings, Unicode tables, stacked repeat semantics, Project names, allowed paths, glob and ignore rules, and truncation against [Rust scan](../../apps/host/src/toolkits/workspace/scan.rs). Bind the remaining Rust roles. |
| Git status, diff, log, show, branches | [Blood Git evidence](../../apps/host-blood/src/toolkits/workspace/git_evidence.blood) provides these five operations. The Full Access Worker binds them. | Check selectors, snapshot pins, diff limits and status shape against [Rust Git](../../apps/host/src/toolkits/workspace/git.rs). A Worker read from its Worktree does not establish parity for other role and snapshot scopes. |
| `bash`, saved output and filters | [Worker](../../apps/host-blood/src/transport/worker_bash.blood) and [Restricted Worker](../../apps/host-blood/src/transport/restricted_bash.blood) share filter receipts and check cancellation before returning bytes. The [output store](../../apps/host-blood/src/toolkits/codemode/bash_output.blood) holds a writer lease through settlement, reaps evicted output after commit, and reconciles spools at startup. | Verify descriptor-pinned launch and Git view parity and exercise direct stdout read failure. Bind the other Rust Bash roles. [Rust Bash](../../apps/host/src/toolkits/workspace/bash.rs) |
| `web_fetch` | [Blood web tool](../../apps/host-blood/src/toolkits/workspace/web_fetch.blood) and [native web reader](../../apps/host-blood/iroh/src/bin/sakti-web-fetch.rs) handle bounded requests, content formats, redirects and public-address checks. Full Access and Restricted Workers can call it when the helper is configured. Worker overflow readback passed over Iroh. | Bind the other Rust roles that permit web fetch. [Rust web fetch](../../apps/host/src/toolkits/workspace/web_fetch.rs) |
| Shared path and argument policy | Blood has [path guards](../../apps/host-blood/src/toolkits/workspace/paths.blood) and scoped mounts. | Rust has operation- and role-specific path resolution and argument validation. Compare treatment of external reads, pinned paths, denied writes, alias conflicts and races. [Rust paths](../../apps/host/src/toolkits/workspace/paths.rs) · [Rust strict dispatch](../../apps/host/src/toolkits/strict.rs) |

## Runtime, discovery, and durable state

| Rust subsystem | Blood status and remaining work |
| --- | --- |
| CodeDB binding, backend, isolation, turns, evidence, snapshots and result projection | Six model operations (`context`, `explain`, `callpath`, `symbol`, `callers`, `outline`) exist. Full Access Worker and candidate-pinned Verify have exercised runtime paths. Rust role coverage, Landlock/syscall restrictions versus Blood's sandbox, index lifecycle, backend labels and stale/snapshot semantics still need parity checks. [Rust CodeDB](../../apps/host/src/toolkits/codedb/mod.rs) · [Rust isolation](../../apps/host/src/toolkits/codedb/isolation.rs) · [Blood backend](../../apps/host-blood/src/toolkits/codemode/codedb_backend.blood) |
| Code Mode declarations, formatter, catalog, provider port and MCP | Blood checks active grants and alias collisions and handles `tool_search` and `tool_call` in the helper path. Rust declaration rendering, namespace guides, role-dependent signatures and examples, output formatting, and provider MCP/native-tool interception still require differential coverage. [Rust declarations](../../apps/host/src/toolkits/codemode/declarations.rs) · [Rust MCP](../../apps/host/src/toolkits/mcp.rs) · [Blood discovery](../../apps/host-blood/src/toolkits/codemode/discovery.blood) |
| Script supervision and durable store | Blood has a Psychoscript process bridge and scoped deadlines. No equivalent production path was found for Rust's general `codemode_store` snapshot and atomic store delta + run settlement. Accesses to `codemode_runs` from approval code show that admission can inspect a row, not that all scripts get the Rust run lifecycle. [Rust supervisor](../../apps/host/src/toolkits/codemode/supervisor.rs) · [Rust store](../../apps/host/src/toolkits/codemode/store/mod.rs) · [Blood process](../../apps/host-blood/src/toolkits/codemode/process.blood) |
| Approval, session consent and artifacts | Blood has approval storage, leases, admission policy, artifact reads and Worker overflow. Restricted Worker tests cover some write and Bash decisions. Live composer-mode changes, in-flight approval/lease transitions, broader role attachment and overflow publication and cleanup still need coverage. [Rust approvals](../../apps/host/src/toolkits/codemode/approvals.rs) · [Blood admission](../../apps/host-blood/src/toolkits/codemode/approval_admission.blood) · [Blood artifact publication](../../apps/host-blood/src/toolkits/codemode/artifact_publish.blood) |
| Assessment and turn environment | Blood has a production Assessment runner, assignment and result journal, inherited Merge repair, and Worker recovery advice. Native Pi continuation and Graph Merge repair remain open. [Blood runtime](../../apps/host-blood/src/transport/assessment_runtime.blood) · [Rust assessment](../../apps/host/src/toolkits/codemode/assessment.rs) · [Rust turn environment](../../apps/host/src/toolkits/codemode/turn_environment.rs) |
| Script management | Blood provides discovery, durable runs and a native process bridge for `manage_script`. Check Rust `script.manage` naming and schemas, non-Worker grants, package manager handling, process cleanup and stale Worktree behavior. [Rust scripts](../../apps/host/src/toolkits/scripts/mod.rs) · [Blood script tool](../../apps/host-blood/src/toolkits/scripts/manage_tool.blood) |
| Skill reader | Blood `read_skill` can serve pinned revision files and has exercised delivery dispatch. Compare Rust `read_skill`, input selection, inventory, project and role scoping, output metadata and read-with-paging behavior. [Rust skill reader](../../apps/host/src/toolkits/skill_reader.rs) · [Blood delivery](../../apps/host-blood/src/skills/delivery.blood) |
| Worker observation, activity and snapshots | Blood implements `worker.list`, `worker.status`, and `worker.read`. Focused tests cover role fences and cursor isolation. Check live ACP observation, snapshot verification, and general tool activity settlement. [Blood observation](../../apps/host-blood/src/toolkits/worker_observation/observe.blood) · [Rust observation](../../apps/host/src/toolkits/worker_observation/mod.rs) · [Rust activity](../../apps/host/src/toolkits/activity.rs) · [Rust snapshot](../../apps/host/src/toolkits/snapshot.rs) |
| Domain tools, Leader queue and subagents | No equivalent full callable surface found for `list_missions`, `get_mission`, `orchestration_status`, `message_worker`, `manage_work_slice`, `message_leader`, `complete_task`, `update_todos`, `get_verify_findings`, `propose_repair_slices`, `explore`, `delegate_subagent` or the subagent inspection and continuity paths. Some actions have separate Host APIs. Verify queue execution and recovery as well as tools. [Rust domain](../../apps/host/src/toolkits/domain.rs) · [Rust dispatch](../../apps/host/src/toolkits/mod.rs) · [Rust Leader](../../apps/host/src/toolkits/leader.rs) · [Rust subagents](../../apps/host/src/toolkits/subagents.rs) |

## Role coverage

The [Rust role matrix](../../apps/host/src/toolkits/codemode/roles.rs) defines
ten roles. The [Blood role matrix](../../apps/host-blood/src/toolkits/codemode/role_grants.blood)
defines four, with extra bindings at runtime. The following are partial
matches based on the dispatch paths above.

| Rust role | Closest Blood runtime and remaining coverage |
| --- | --- |
| Captain | Pinned scans and CodeDB, Project list/open, skill reads, web fetch and foreground Explore are bound. Focused tests cover Project scoping and frozen external grants. Check remaining orchestration and role-specific discovery behavior. |
| Project Onboarding | The bound ACP flow exercises its review tool and the active draft's raw and anchored reads, list, find, and grep over Iroh. The fixture also checks foreign Project refusal. Remaining Rust workspace operations, Bash, evidence, orchestration and subagent grants are unverified. |
| Leader Specify | The active draft supports canonical scans and mutations, legacy workspace edits, Bash, skill reads, proposal submission and optional read-only CodeDB. Focused tests cover Project and turn fences and the effect of a mode or phase change on a pending edit. The live scanner and integrated consent scenarios remain open. |
| Leader Build | Canonical scans and writes, read-only CodeDB, script management, coordination, foreground Explore and confined Bash have production bindings. Focused tests cover separate approval targets, pinned Bash cwd selection and saved output replay. Live Iroh session continuity and remaining discovery cases are open. |
| Leader Done | A dedicated read-only dispatcher uses the stored Project tree for scans and CodeDB. Focused tests cover earlier pinned content, foreign Projects and refusal of writes and takeover. |
| Build Worker | Full Access and Restricted bind canonical scans, workspace mutations, Git evidence, CodeDB and script management. Restricted mutations use the permission continuation. Remaining areas include exact hashline edge cases, scoped Bash, and session replay. |
| Verify | Both single- and multi-Project paths have candidate-pinned CodeDB. Confirm the remaining Rust pinned reads/evidence and role-specific restrictions. A tool-free fallback also exists. |
| Assessment | The Assessment runner narrows execution to the saved assignment. Focused tests cover proof admission, settlement and exact replay. Native continuation and Graph Merge repair remain open. |
| Subagent Explore | Foreground dispatch uses pinned Project scans and frozen external grants for Captain, Onboarding and Leader. Focused tests cover denied foreign paths, background refusal and receipt replay. Native continuation remains open. |
| Subagent General | No dedicated matching toolkit role or continuity path found. |

## Acceptance order

1. Start with anchored `read` and `hashline_edit` together. Compare the same
   fixture through Rust and Blood, including a changed file and invalid tag,
   then exercise a Restricted Worker approval and Full Access dispatch.
2. Compare canonical filesystem schemas and replies, then scan, Git, Bash,
   scripts, skills and CodeDB. Test each under every role that grants it,
   including a denied call under a role that must never expose it.
3. Verify general script persistence, approvals, artifacts and provider
   discovery, then add the missing runtime roles and domain tool bindings.
   Test replay, interrupted work and restart wherever the Rust contract
   retains state.

## Worker implementation follow-up

- Anchored reads and single-file hashline edits now share a per-Worker
  snapshot store. The current edit engine covers replacements, inserts and
  cuts. Rust's stale-anchor relocation, unseen-line retries, no-op loop
  escalation, path normalization and exact diff layout remain open.
- The Worker skill reader now accepts canonical listing and name requests
  in addition to pinned ID requests. Check cross-role inventory and reply
  parity separately, including legacy and local skill visibility.
- Full Access and Restricted Workers and Build Leader now expose the canonical
  `script.manage` request. Focused tests cover approval, ownership and scope.
  Integrated cancellation and exact replay still need headless acceptance.
