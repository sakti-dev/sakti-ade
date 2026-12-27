# Host Toolkit parity audit

Baseline `2b1e376b`. This is a source comparison of the Rust toolkit tree,
the Blood toolkit tree, and their production callers. A matching filename,
an allowlist entry, or an HTTP/Iroh endpoint for similar data does not prove
that an ACP caller can use the same tool. Earlier headless runs are evidence
only for the operations and roles they exercised. This audit ran no new
runtime tests.

## Workspace tools

| Rust surface | Blood implementation and dispatch | Gap to close |
| --- | --- | --- |
| `read` with paging and `raw` or `anchored` | [Worker scan adapter](../../apps/host-blood/src/transport/worker_scan.blood) handles paging and raw reads. [Files](../../apps/host-blood/src/toolkits/workspace/files.blood) has a separate bounded `workspace.read_text` service. | [Rust scan](../../apps/host/src/toolkits/workspace/scan.rs) can return tag and anchored content associated with the edit store. Blood rejects explicit `anchored` and does not emit those fields when the format is omitted. |
| `hashline_edit` | The name appears in [permission policy](../../apps/host-blood/src/workers/permission_policy.blood). The [Worker dispatcher](../../apps/host-blood/src/transport/worker_toolkit.blood) does not bind it. | Port the paired anchored read and edit flow in [Rust fs](../../apps/host/src/toolkits/workspace/fs.rs) and [hashline-edit](../../crates/hashline-edit/src/lib.rs). Match tag validation, stale-file refusal, edit result fields and updated excerpt. |
| `edit`, `write` | `workspace.edit_text` applies exact text spans, and `workspace.write_text` takes `project`, `path`, `text` and optional `previous`. | Rust tools accept the forms in the [catalog](../../apps/host/src/toolkits/codemode/catalog.rs), including `content` for `write`, and expose edit diff and changed-line metadata. Check all-or-nothing writes, aliases, ambiguity and limits. |
| `apply_patch` | [Canonical patch](../../apps/host-blood/src/toolkits/workspace/canonical_patch.blood) serves Full Access and Restricted Workers. It takes Rust's `input` and returns the added, modified and deleted lists, diff and truncation flag. Focused tests cover ordered partial effects and snapshot invalidation. | Match Rust's diff tie-breaks for repeated lines and output above the Blood diff matrix budget. Check other Rust role bindings. [Rust patch](../../apps/host/src/toolkits/workspace/apply_patch.rs) |
| `ls`, `find`, `grep` | Full Access and Restricted Workers use [live scan](../../apps/host-blood/src/toolkits/workspace/scan.blood). Verify uses [pinned scan](../../apps/host-blood/src/toolkits/workspace/pinned_scan.blood) even when CodeDB is absent. Both share the bounded Unicode matcher and reject Rust-incompatible lookaround and numeric backreferences. | Compare engine ceilings, Unicode tables, stacked repeat semantics, Project names, allowed paths, glob and ignore rules, and truncation against [Rust scan](../../apps/host/src/toolkits/workspace/scan.rs). Bind the remaining Rust roles. |
| Git status, diff, log, show, branches | [Blood Git evidence](../../apps/host-blood/src/toolkits/workspace/git_evidence.blood) provides these five operations. The Full Access Worker binds them. | Check selectors, snapshot pins, diff limits and status shape against [Rust Git](../../apps/host/src/toolkits/workspace/git.rs). A Worker read from its Worktree does not establish parity for other role and snapshot scopes. |
| `bash`, saved output and filters | [Worker](../../apps/host-blood/src/transport/worker_bash.blood) and [Restricted Worker](../../apps/host-blood/src/transport/restricted_bash.blood) share filter receipts and check cancellation before returning bytes. The [output store](../../apps/host-blood/src/toolkits/codemode/bash_output.blood) reaps evicted output after commit and reconciles spools at startup. | Verify descriptor-pinned launch and Git view parity, capture-failure status, run-long writer locks, and settled spool permissions. Bind the other Rust Bash roles. [Rust Bash](../../apps/host/src/toolkits/workspace/bash.rs) |
| `web_fetch` | [Blood web tool](../../apps/host-blood/src/toolkits/workspace/web_fetch.blood) and [native web reader](../../apps/host-blood/iroh/src/bin/sakti-web-fetch.rs) handle bounded requests, content formats, redirects and public-address checks. Full Access and Restricted Workers can call it when the helper is configured. Worker overflow readback passed over Iroh. | Bind the other Rust roles that permit web fetch. [Rust web fetch](../../apps/host/src/toolkits/workspace/web_fetch.rs) |
| Shared path and argument policy | Blood has [path guards](../../apps/host-blood/src/toolkits/workspace/paths.blood) and scoped mounts. | Rust has operation- and role-specific path resolution and argument validation. Compare treatment of external reads, pinned paths, denied writes, alias conflicts and races. [Rust paths](../../apps/host/src/toolkits/workspace/paths.rs) · [Rust strict dispatch](../../apps/host/src/toolkits/strict.rs) |

## Runtime, discovery, and durable state

| Rust subsystem | Blood status and remaining work |
| --- | --- |
| CodeDB binding, backend, isolation, turns, evidence, snapshots and result projection | Six model operations (`context`, `explain`, `callpath`, `symbol`, `callers`, `outline`) exist. Full Access Worker and candidate-pinned Verify have exercised runtime paths. Rust role coverage, Landlock/syscall restrictions versus Blood's sandbox, index lifecycle, backend labels and stale/snapshot semantics still need parity checks. [Rust CodeDB](../../apps/host/src/toolkits/codedb/mod.rs) · [Rust isolation](../../apps/host/src/toolkits/codedb/isolation.rs) · [Blood backend](../../apps/host-blood/src/toolkits/codemode/codedb_backend.blood) |
| Code Mode declarations, formatter, catalog, provider port and MCP | Blood checks active grants and alias collisions and handles `tool_search` and `tool_call` in the helper path. Rust declaration rendering, namespace guides, role-dependent signatures and examples, output formatting, and provider MCP/native-tool interception still require differential coverage. [Rust declarations](../../apps/host/src/toolkits/codemode/declarations.rs) · [Rust MCP](../../apps/host/src/toolkits/mcp.rs) · [Blood discovery](../../apps/host-blood/src/toolkits/codemode/discovery.blood) |
| Script supervision and durable store | Blood has a Psychoscript process bridge and scoped deadlines. No equivalent production path was found for Rust's general `codemode_store` snapshot and atomic store delta + run settlement. Accesses to `codemode_runs` from approval code show that admission can inspect a row, not that all scripts get the Rust run lifecycle. [Rust supervisor](../../apps/host/src/toolkits/codemode/supervisor.rs) · [Rust store](../../apps/host/src/toolkits/codemode/store/mod.rs) · [Blood process](../../apps/host-blood/src/toolkits/codemode/process.blood) |
| Approval, session consent and artifacts | Blood has approval storage, leases, admission policy, artifact reads and Worker overflow. Restricted Worker tests cover some write and Bash decisions. Live composer-mode changes, in-flight approval/lease transitions, broader role attachment and overflow publication and cleanup still need coverage. [Rust approvals](../../apps/host/src/toolkits/codemode/approvals.rs) · [Blood admission](../../apps/host-blood/src/toolkits/codemode/approval_admission.blood) · [Blood artifact publication](../../apps/host-blood/src/toolkits/codemode/artifact_publish.blood) |
| Assessment and turn environment | No corresponding Assessment toolkit runner and journal surfaced in Blood's role grants. Review or repair results alone do not cover assessment recovery, output admission, or role-specific native environment construction. [Rust assessment](../../apps/host/src/toolkits/codemode/assessment.rs) · [Rust turn environment](../../apps/host/src/toolkits/codemode/turn_environment.rs) |
| Script management | Blood provides discovery, durable runs and a native process bridge for `manage_script`. Check Rust `script.manage` naming and schemas, non-Worker grants, package manager handling, process cleanup and stale Worktree behavior. [Rust scripts](../../apps/host/src/toolkits/scripts/mod.rs) · [Blood script tool](../../apps/host-blood/src/toolkits/scripts/manage_tool.blood) |
| Skill reader | Blood `read_skill` can serve pinned revision files and has exercised delivery dispatch. Compare Rust `read_skill`, input selection, inventory, project and role scoping, output metadata and read-with-paging behavior. [Rust skill reader](../../apps/host/src/toolkits/skill_reader.rs) · [Blood delivery](../../apps/host-blood/src/skills/delivery.blood) |
| Worker observation, activity and snapshots | Blood has Worker attempts, activity and Iroh projections. No matching grant/dispatch was found for `worker.list`, `worker.status`, `worker.read`, snapshot verification or Rust's general tool activity settlement. Audit caller fences, stable identity and cursor shape through ACP. [Rust observation](../../apps/host/src/toolkits/worker_observation/mod.rs) · [Rust activity](../../apps/host/src/toolkits/activity.rs) · [Rust snapshot](../../apps/host/src/toolkits/snapshot.rs) |
| Domain tools, Leader queue and subagents | No equivalent full callable surface found for `list_missions`, `get_mission`, `orchestration_status`, `message_worker`, `manage_work_slice`, `message_leader`, `complete_task`, `update_todos`, `get_verify_findings`, `propose_repair_slices`, `explore`, `delegate_subagent` or the subagent inspection and continuity paths. Some actions have separate Host APIs. Verify queue execution and recovery as well as tools. [Rust domain](../../apps/host/src/toolkits/domain.rs) · [Rust dispatch](../../apps/host/src/toolkits/mod.rs) · [Rust Leader](../../apps/host/src/toolkits/leader.rs) · [Rust subagents](../../apps/host/src/toolkits/subagents.rs) |

## Role coverage

The [Rust role matrix](../../apps/host/src/toolkits/codemode/roles.rs) defines
ten roles. The [Blood role matrix](../../apps/host-blood/src/toolkits/codemode/role_grants.blood)
defines four, with extra bindings at runtime. The following are partial
matches based on the dispatch paths above.

| Rust role | Closest Blood runtime and remaining coverage |
| --- | --- |
| Captain | Plan exploration has pinned workspace read/search and skill read. Captain scan, broader CodeDB and web grants, orchestration and subagents remain open. |
| Project Onboarding | Dedicated Onboarding flow has its own binding and review tool. Full Rust workspace, Bash, evidence, orchestration and subagent grants are unverified. |
| Leader Specify | Specify exposes file reads and writes, structured edits, skill read and proposal submission. Rust hashline, scan, Bash, CodeDB, web, orchestration and subagent surfaces are incomplete. |
| Leader Build | Build and repair APIs exist. Dedicated runtime parity for Leader Build tools and continuity remains open. |
| Leader Done | No equivalent dedicated toolkit role found. |
| Build Worker | Full Access and Restricted paths differ. Full Access has extra scan, Git and CodeDB bindings that Restricted does not use. Both lack canonical hashline and other workspace contract details. |
| Verify | Both single- and multi-Project paths have candidate-pinned CodeDB. Confirm the remaining Rust pinned reads/evidence and role-specific restrictions. A tool-free fallback also exists. |
| Assessment | No dedicated matching toolkit role found. |
| Subagent Explore | Pinned Plan reads do not establish an Explore subagent grant, dispatch, observation or recovery path. |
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
- Full Access Workers now have the canonical `script.manage` request.
  Leader Build dispatch and Restricted Worker script admission remain open.
