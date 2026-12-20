# CodeDB readiness before agent turns

Status. Implemented for the local Linux Host and the runtimes supported by shared Code Mode. The Host tests exercise the pinned CodeDB binary and the pre-dispatch failure path. Live model qualification remains a separate release check.

## Decision

Every turn with authorized source scope waits until CodeDB has a queryable index for that exact scope. The Host starts warming indexes before the user needs them, rechecks readiness immediately before sending a model request, and reports a specific blocker if preparation fails. An unscoped Captain chat, a General subagent, or an internal assessment with no source grant can start immediately.

CodeDB handles structural exploration. Sakti's workspace tools remain available for exact checkout evidence, including changes made during a turn. Verify uses only the evidence commit and authorized paths selected by the Host.

Before this change, production Code Mode declared CodeDB tools without an index backend, so valid calls returned the unindexed fallback. The shared Host now reuses the pinned backend and source-view checks from the Worker bridge and binds the prepared index to each turn's grant. [Comparative research](../research/codedb-vs-workspace-tools.md) · [Code Mode port](../../apps/host/src/toolkits/codemode/port.rs#L29) · [CodeDB backend](../../apps/host/src/toolkits/codedb/backend.rs#L42)

## Runtime contract

```mermaid
flowchart TD
    A[Turn or subagent requested] --> B[Resolve authorized source scope]
    B --> C{Source grant?}
    C -->|None| G[Dispatch with role tools]
    C -->|One or more sources| D[Await ready index for each source]
    D -->|All ready and grant still valid| E[Attach scoped CodeDB and dispatch]
    D -->|Unavailable, timeout, or scope revoked| F[Report blocker before dispatch]
    D -->|Cancelled| H[Cancel pending turn]
```

A ready index belongs to a specific source identity, content generation, visibility policy, and CodeDB build. A completed scan must be queryable for that generation through the backend Sakti will actually use. A running process, the existence of a snapshot, or a raw upstream readiness string alone is insufficient. An empty checkout or a successfully scanned source set with zero recognized symbols can be ready once the Host independently confirms scan completion for that view. An unreadable checkout, a failed scan, or a scope that exceeds a supported limit is a preparation failure.

Resolve source identity from the Host grant. The active project tab, a provider's process directory, and a model's tool arguments cannot widen it. When a turn has several Projects, prepare all its authorized views concurrently with bounded Host concurrency. A query in a multi-Project turn must select an authorized Project using the existing scope rules.

| Turn | Source view |
| --- | --- |
| Captain with Projects | The authorized Project checkouts frozen for this turn. |
| Project Onboarding | The isolated onboarding worktree, once its setup is complete. |
| Specify and Leader follow-ups | The exact Project, Mission worktree, or recorded evidence views granted for the phase. Re-resolve after a phase transition, including Review and Done. |
| Build Worker and resumed Worker chat | The assigned attempt worktree. Two Workers on the same Project can have different indexes. |
| Verify | The frozen review commit for each Project, filtered to its authorized evidence. Prepare a read-only view from Git objects. |
| Explore subagent | Only the narrowed Projects or evidence granted by its parent for that child run. |
| Captain without Projects, General subagent, internal assessment | No index wait where the role has no source grant. |

## Phase 1. Build the shared Host index module

- Reuse the existing CodeDB process supervision, pinned binary, local-only queries, and isolated source-view checks where they fit. Keep the provider settings and credentials out of the index process. The Host owns source selection and index refresh.
- Use one module to prepare a set of authorized sources and bind query access for a turn. Keep the existing Code Mode query seam and remove normal production reliance on a nullable backend for source-bearing turns. Confirm the exact production call sites for Captain, onboarding, Leader, Worker, Verify, and child runs. [Code Mode query seam](../../apps/host/src/toolkits/codemode/supervisor.rs#L118) · [Subagent dispatch](../../apps/host/src/toolkits/subagents.rs#L685)
- Identify live views by checkout identity and content generation. Identify pinned views by repository identity, full commit ID, and the effective evidence policy. Include index format and backend version in cache compatibility. Check scope on every query even when reusable cache data exists.
- Deduplicate concurrent requests for the same view. Cancelling a waiter must detach that waiter without cancelling an index build still needed by another turn. Bound concurrent scans, retained processes, and disk usage. Reap or evict idle and revoked entries. Revalidate reusable index data after Host restart.
- Provision or validate CodeDB through the Host's existing managed tooling. Surface installation, unreadable source, and backend startup failures explicitly. Adopt measured limits for supported views and report a clear failure when exceeded. [Current pin and provision flow](../development.md#provision-local-codedb-for-full-access-workers-linux)

**Exit check.** A Host-backed test can read a known symbol from a real pinned CodeDB process. Concurrent requests share one preparation, distinct worktrees yield their own symbols, and cold, empty, cancelled, failed, and timed-out preparations each produce the expected result.

## Phase 2. Gate turn dispatch and expose waiting status

- Warm indexes on Project open or registration and on onboarding, Mission, Worker, and Verify view creation. Treat the warmup as advisory. The dispatch precondition still applies if the warmup was skipped, failed, or became stale.
- Keep the accepted turn and submitted message visible during preparation. Publish a waiting reason such as **Indexing project…** through the existing turn observation path. Preserve turn identity on reconnect. For automated Workers and subagents, report the same preparation reason through the existing execution status.
- Enable the gate for live checkout roles once their query path works. Wire Verify into the same gate in Phase 3, when pinned indexing is ready. Revalidate the source generation, grant, and cancel state before releasing the provider request. Apply the gate before a new prompt, resumed-session prompt, or provider-directed message that starts or steers work. An already-running turn continues while a new message waits. If that turn ends or changes generation, resolve the queued message under the existing delivery rules and check readiness for its actual destination. Stop and permission decisions continue immediately under the existing rules.
- Keep index preparation outside provider execution timeouts. Give it a bounded wait and report the affected Project and reason if the wait ends. Keep automated work on the existing recovery path with a typed index-preparation failure. Show retry guidance to the user while preserving the message.
- Persist enough state to distinguish accepted preparation from provider dispatch. Restart may reconstruct a pending wait using the same turn identity where the existing dispatch contract proves the provider was never called. Preserve the existing uncertain-dispatch fence and finish cancellation without sending a late prompt. Retrying a confirmed preparation failure reuses the submitted message and follows the role's existing retry identity rules.

**Exit check.** A spy adapter receives zero provider requests while an authorized view is still indexing, on failure, or after cancellation. It receives one request after every view is ready. The same rules hold for live chat, resumed turns, scheduled Workers, child runs, reconnect, and Host restart. A no-project Captain turn starts without starting CodeDB.

## Phase 3. Enforce freshness during the turn and add pinned Verify

- Invalidate the affected generation when the Host writes, edits, moves, or removes files. Recheck after shell commands and on external edits, branch changes, repository replacement, and view revocation. File watchers can schedule warmup. Use source identities and generation checks to establish freshness at query time.
- If a CodeDB call encounters a changed view, refresh within the call budget. If refresh cannot finish, return a typed retryable result. The active turn can still use authorized direct workspace tools. Discard results if the underlying generation or grant changes while the query runs.
- Build Verify's index from the exact committed tree and approved visibility rules. Apply the pinned evidence policy to the projected files, query results, and evidence accounting. Establish how returned snippets and source locations count toward the existing evidence budget and whether they satisfy the verdict evidence requirement. Preserve the verdict gate until those checks are proven. Keep exact file tools pinned to the same reviewed tree. Enable Verify's catalog and dispatch gate together once the pinned query path works.
- Measure startup and repeat-call costs for real repositories, including changes within a busy worktree. Use those results to decide how much of the existing manifest recapture can safely be avoided. [Verify evidence access](../../apps/host/src/missions/verify/codemode.rs#L97) · [Current scanner freshness checks](../../apps/host/src/toolkits/codedb/backend.rs#L42)

**Exit check.** After a write or branch change, a CodeDB query returns evidence from the new authorized generation or returns a typed unavailable result. A direct read can see a just-edited file immediately. Verify waits for the pinned index, searches the pinned commit when the live file differs, and enforces its evidence grant and budget across both tool families.

## Phase 4. Publish the smaller tool catalog

- Lead with `codedb_context`, `codedb_explain`, and `codedb_callpath` for structural exploration. Keep `codedb_symbol`, `codedb_callers`, and `codedb_outline` discoverable for focused follow-ups.
- Keep `read` and `ls` inline in source-bearing roles. Keep `find` and `grep` inline in roles without Bash and discoverable in roles with Bash. Tell agents to use `grep` for literal text, regex, and scoped complete searches. Keep Bash for commands, tests, and pipelines under its existing permissions.
- Remove `codedb_list_dir`, `codedb_read`, and `codedb_search` from standard discovery after updating role instructions and examples. Keep `codedb_status` for Host diagnostics. Keep historical tool names renderable in chat. [Tool-by-tool decisions](../research/codedb-vs-workspace-tools.md#what-i-would-ship)

**Exit check.** Catalog and dispatch tests cover each role, including missing capability and no-source cases. An end-to-end run uses CodeDB for a real navigation question and an exact workspace lookup in the same turn. Verify resolves a symbol from the frozen review view.

## Release verification

Run the focused Host tests first, then the Forge workspace tests and Host smoke. Where waiting state reaches the Client, run NSH checks and the tests for reconnect, cancellation, and error presentation. Qualify the shared path on Pi, Codex, and Mistral Vibe through normal launch and resume with a disposable Project. Record preparation latency for cold and warm turns, coalesced scans, and typed failure reasons without logging project contents. [Host and Client verification commands](../development.md#build-and-test)

The release gate is a successful production CodeDB call after a real readiness wait, plus proof that no scoped turn reaches a provider before its required indexes are ready. Verify with pinned evidence is part of that gate.
