# Client–Host protocol

The Host serves the [Plan services contract](../plans/parallel-plan-services.md): Exploration lookup, agent discovery/profiles/preferences, and Mission proposal/approval/first-Leader-attempt routes. Executable wire types live in `crates/protocol/src/{exploration,agent,mission}.rs`; shared JSON fixtures cover their shapes. Agent discovery currently exposes the managed Mistral Vibe adapter as supported; other detected runtimes are explicitly unsupported until an adapter exists.

The Client performs a versioned health check before opening global Plan. The Rust wire types and constants live in `crates/protocol`. The TSX Client validates the JSON response in `apps/client/src/shared/host/host-connection.ts`. Update both sides and their contract tests together when the wire format changes.

| Item | Contract |
| --- | --- |
| Endpoint | `GET http://127.0.0.1:47735/v1/health` |
| Success | HTTP 200, `Content-Type: application/json` |
| Body | `{"protocol_version":1,"status":"ok"}` |
| Unknown path | HTTP 404 |
| Startup diagnostic | Invalid address and bind failure exit nonzero |

Host listens on `127.0.0.1:47735` by default. `SAKTI_HOST_ADDR` overrides it with a numeric loopback socket address, including an IPv6 loopback address. Port `0` lets the OS select a port. A successful bind produces a JSON log record on stderr with `.fields.event` set to `host_started` and `.fields.address` set to the effective address. The Client probes the fixed default endpoint.

The Client shows **Host connected** on a valid HTTP 200 response for protocol version 1. A transport error or non-200 response shows **Host unavailable**. An invalid or unrecognized payload shows **Invalid Host response**. A valid payload with a different protocol version shows **Incompatible Host version**. **Check again** repeats the probe.

## Local Project registry

The Client asks the Host to register a new local folder after native picker confirmation. Opening a recent Project revalidates its saved path using the same registration route. Canceling the picker does not send a request. The registry uses JSON and `Cache-Control: no-store`.

| Request | Result |
| --- | --- |
| `GET /v1/projects` | `200` with `{"projects":[...]}` (empty on a fresh Host) |
| `POST /v1/projects` with `{"path":"<absolute local directory>"}` | `201` with a new Project, or `200` with the already registered Project |
| `POST /v1/projects/clone` with `{"url":"<https:// or ssh:// URL>","destination":"<absolute parent directory>"}` | Clone to a new child directory named after the repository, then register it |
| Clone target already exists | `409`, `destination_exists` |
| Clone fails or times out | `502`, `clone_failed` |
| Malformed request or nonabsolute path | `400`, `invalid_request` |
| Not a readable Git working tree with a resolvable HEAD (including bare/unborn/missing repositories) | `422`, `invalid_checkout` |
| Storage unavailable | `503`, `store_unavailable` |

Errors use `{"code":"<error>"}`. Each Project contains `project_id` (a Host-issued UUID), `name` (checkout basename), and `root_path` (canonical checkout root). Nested folders normalize to their checkout root. Path aliases and linked worktrees deduplicate by the private canonical Git common directory; the first registration's root, ID, and name remain unchanged. Independent clones are separate Projects, even with the same remote.

### Project checkout views

Outside a Mission, the active Project tab determines the checkout for `GET /v1/projects/{id}/files` and `GET /v1/projects/{id}/git`. Files accepts an optional repository-relative `path` for a text preview. Git reports staged, unstaged, and untracked changes against the captured HEAD. Both read only from the registered checkout. `GET /v1/projects/{id}/scripts` discovers scripts and returns managed runs. `POST` on the same path accepts the existing script actions, with runs scoped to the registered checkout.

### Project Onboarding

`GET /v1/projects/{project_id}/onboarding` looks up the Project's setup Mission and returns its conversation or a preflight with the checkout's changed paths and a snapshot token. The Captain card sends `{"action":"prepare"}` to that endpoint to create or reopen the same Mission. The response includes its `mission_id`. `GET /v1/missions/{id}` exposes `workflow: "onboarding"`, and clients use `GET` and `POST /v1/missions/{id}/onboarding` to read and act on its setup conversation.

| Action | Result |
| --- | --- |
| `{"action":"start","token":"…","commit_existing":false}` | `202` after accepting a setup turn. Legacy `token` is not authorization. `commit_existing:true` is refused; use the separate explicit confirmation. |
| `{"action":"message","text":"…"}` | `202` after accepting a follow-up in the same conversation. An optional `selection` changes the next runtime/model, not the Mission or pending proposal. |
| `{"action":"confirm","proposal_id":"…"}` | `200` after confirming the exact proposal to commit changes already in the registered checkout. A stale proposal returns `409`. |
| `{"action":"complete","attempt":"…"}` | `200` after the reviewed commit reaches the local target branch. Repeating completion for the same review is safe. |

Prepare and Start require an available default agent before creating the Mission. The onboarding transcript survives Client and Host restarts. The kickoff asks the agent to inspect the isolated Project through Code Mode before reporting its understanding. After discussing setup and receiving user confirmation to proceed, the agent can write scoped changes in the draft worktree and call `onboarding.ready` to stage their Git diff for review. The Client opens that diff separately from **Onboarding Ready**.

Onboarding owns one logical transcript per Mission, independent of the picker. Each turn gets a fresh scoped grant and a private empty provider cwd outside the worktree. The Host reuses only a checkpoint covering the latest completed exchange under the same selection, authority and catalog. The adapter must also verify the runtime, profile/account, model, native ID and session root. An old checkpoint without verified coverage is not an authority to continue. A switch back to A after success with B starts a replacement seeded with the newest complete pairs (up to 64 KiB, in order), not A's stale decisions. Retained sessions do not repeat the seed. Partial replies remain visible but are not replayed as completed answers. A changed selection cannot clear a pending approval, approve a draft, or take over an uncertain dispatch.

Pi uses its native system prompt. Codex continuity uses native developer instructions and a verified app-server thread. Vibe uses a bounded escaped instruction envelope on the initial turn or a confirmed refresh. Subsequent compatible turns omit standing instructions. Vibe profiles without a verifiable persistent session can still start a fresh turn with completed Host history. If a turn was bound to a saved Vibe session and the load is rejected, the Host blocks dispatch. The Context Inspector separates effective Host instructions from actual adapter input and reports the session transition and instruction delivery when captured. These contracts cover Onboarding, Captain, and Leader.

Complete rechecks the review and fast-forwards the local branch used to start onboarding. If the branch advanced without touching the reviewed paths or setup files, Sakti applies the exact reviewed changes on top of its current tip. It preserves unrelated staged and unstaged edits. A rewritten branch, changed draft, or path conflict returns `409` and preserves the draft. For path conflicts the response names the blocking files. Role preferences take effect when the Mission reaches Done. Runtime startup loads the selected installations only for the role and Project in scope.

The Captain card includes its selected `permission_mode` in Onboarding Prepare or Start. Accepted values are `ask_for_approval`, `accept_edits`, and `full_access`. A new Onboarding session snapshots the value and returns it in `session.permission_mode`. Opening an existing session keeps its saved choice. Between turns, send `{"action":"set_permission_mode","attempt":"<current attempt>","permission_mode":"full_access"}` to change the mode. A stale attempt or active turn returns `409`. Individual tool approval and the human Complete action are independent.

The Client includes the same Captain preference in the human `POST /v1/mission-proposals/{id}/approval` request. The Host saves it with the resulting Mission and applies it during Specify. When the Build lifecycle starts, the saved mode seeds the Worker permission policy. Mission detail exposes the effective `permission_mode`, including later Build mode changes made through the Worker permission endpoint.

## Sakti-managed skills

The loopback Host accepts explicit installs from a public GitHub repository. The request selects a skill by its catalog slug. Client responses include `id`, `source`, `slug`, `name`, and `enabled`. Managed files live in the Host data directory. Enablement is a local preference for later runtime delivery.

| Request | Result |
| --- | --- |
| `GET /v1/skills/managed` | `200` with `{"skills":[...]}` |
| `POST /v1/skills/managed` with `{"source":"owner/repo","slug":"skill-name"}` | `201` with the new skill disabled, or `200` with the existing install and its current enablement |
| `PUT /v1/skills/managed/{id}` with `{"enabled":true}` | `200` with the updated skill |
| `GET /v1/skills/local` | Local skill inventory, deduplicated by canonical directory. Entries have a nullable `source` and default to disabled. |
| `PUT /v1/skills/local/{id}` with `{"enabled":true}` | `200` with the updated skill if it is still installed |
| `GET /v1/skills/catalog?page=0` | Hosted skills leaderboard. Optional `q` searches the first page. |
| `GET /v1/skills/catalog/sources?page=0` | Hosted repository index. Optional `q` filters by repository name. |
| `GET /v1/skills/catalog/sources/{owner}/{repo}?page=0` | Hosted repository totals and a page of skills |

The Host enrolls anonymously on first catalog access and stores the credential in the Linux Secret Service when available. Without a credential store, the Host keeps the token in memory for its lifetime. The Client receives catalog data and retry information, and credentials stay in the Host. Local installs and toggles work during a catalog outage.

The local inventory scans the shared skill directories under `~/.agents` and `$XDG_CONFIG_HOME/agents` (defaulting to `~/.config/agents`). The Host uses lockfile source metadata for skills it finds on disk. SQLite stores Sakti enablement independently of the original files and lockfiles.

Eligible lifecycle tool grants include `read_skill` when skills are enabled. Calling it with `{}` lists available skills, with `next_offset` available for paging. A call with `name` reads `SKILL.md` or a relative supporting text file selected by `path`. The Host checks the current grant and enablement on every read. It limits text to 12 KiB per file and rejects paths outside the selected skill and links within it. The independent Verify evidence reader and single-action recovery grants retain their existing tool contracts.

The tool descriptor includes a compact catalog of skill names and descriptions from frontmatter. Command-based adapters include the same metadata in the turn instructions. A paginated `read_skill` listing covers skills beyond the advertised catalog. For duplicate names, Host-managed installations take precedence over imported skills. Within each group the Host uses a stable source and slug order. Each name stays bound to the same installation for the life of the grant. Disabling the selected installation makes that name unavailable until the next grant resolves the catalog again.

The routes return JSON with `Cache-Control: no-store`. Errors use `{"code":"<error>"}`. Invalid input returns `400`. Missing skills return `404`, ambiguous matches and installs already in progress return `409`, invalid skill files return `422`, a failed GitHub download returns `502`, and unavailable local storage returns `503`.

## Chat activity stream

Captain can attach completed Explore reports with the optional `brief.explore_worker_ids` field on a Mission proposal. The Host checks that each report's Project scope fits the proposal and pins its current completed attempt to that proposal revision. Approval copies those exact links to the Mission. The Leader can find them with `worker.list` and page through them with `worker.read`. Reports with only a saved preview return `partial`.

For an existing Mission, `POST /v1/missions/{id}/explore-reports` accepts `{"worker_id":"<uuid>"}` and returns the linked Worker and attempt IDs. The same Project scope checks apply. Repeating the request returns the existing link.

The composer saves the desired permission mode on the Host. `GET` and `PUT /v1/plan/permission-mode` read and update Captain's preference for new Missions. `PUT /v1/missions/{id}/permission-mode` updates a delivery Mission and its active Build. Both routes return `{"permission_mode":"accept_edits"}`. A PUT accepts the same object with `ask_for_approval`, `accept_edits`, or `full_access`. Onboarding updates its own mode using the `set_permission_mode` action with the current attempt.

A composer change takes effect for subsequent Host tool calls. A pending approval still requires an explicit decision on the offered command. A stricter selection revokes older session grants and can interrupt executing tools that were admitted under the previous mode. Captain's planning tools retain their existing read-only scope.

The role transcript remains the source for user messages, committed turn outcomes, and Mission actions. The ordered activity feed carries assistant text and observed Code Mode work for the same turn IDs.

- `GET /v1/chat-stream/{scope}/{id}` returns `{cursor, before, events}` from a single SQLite read. Scopes are `plan`, `onboarding`, `specify`, `worker`, `verify`, and `subagent`. Pages are newest first by turn, with events inside each page in ascending sequence. Pass the returned `before` to read an older page. Keep the latest page's cursor for live replay.
- `/v1/ws` accepts `{"type":"subscribe","scope":"plan","id":"captain","after_seq":42}` and delivers newer events in order. Use the last applied sequence to fence duplicates. On a gap or `resync_required`, reload the HTTP projection before resubscribing. The ring is a replay cache. Committed sequence watermarks survive a Host restart. Adjacent historical text deltas can be coalesced, leaving cursor gaps inside the snapshot.
- A tool's ordinal is stable within a turn. `tool_dispatched` marks admission after any applicable permission decision. Pending approvals and subagent launches carry the related ordinal so the Client can show permission on the tool row and hide duplicate delegation tools. A script carries its optional label and a bounded preview. Codex's displayable reasoning summary can populate the Thought row. Provider-private thinking is excluded.

A live Code Mode approval advertises `can_approve_for_session` when the Host can bind a Bash command to its native session and working directory. `POST /v1/codemode/approvals/{approval_id}` accepts `{"decision":"approve_for_session"}` only for such requests. The Host keeps the grant in memory. It applies to the same command, Project checkout, working directory, permission mode, and native agent session. It does not carry to a new session or survive Host restart. The confirmation and `approval_resolved` event use `approved_for_session`. Later matching calls emit `tool_session_approved` with their ordinal when they use the grant. The execution result remains independent of the approval.

## Global Plan

Plan is local to one Host data directory. Opening or reading it never requires a Project. Each submission may explicitly select zero to eight registered Projects. The Plan routes are JSON and use `Cache-Control: no-store`. The health payload and version remain unchanged.

| Request | Result |
| --- | --- |
| `GET /v1/plan` | `200` with turns in durable submission order and `models.scoped` and `models.unscoped` for the next turn without a per-message override |
| `POST /v1/plan/turns` with `{"request_id":"<uuid-v4>","text":"<message>"}` | `202` with the durably accepted running turn |
| Repeat the same ID, exact text, canonical scope, and agent selection | `200` with that turn's current state and no additional execution |
| Repeat an ID with different text, scope, or agent selection | `409`, `request_id_conflict` |
| Submit a new ID while a turn runs | `409`, `turn_in_progress`; duplicate IDs are checked first |
| Non-JSON or malformed body, invalid ID, or blank text | `400`, `invalid_request` |
| Invalid Project UUIDs or more than eight distinct Project IDs | `400`, `invalid_request` |
| New submission selecting an unknown Project ID | `422`, `unknown_project` |
| New submission selecting an unavailable runtime, model, profile, or option | `422`, `agent_selection_unavailable` |
| Text over 8 KiB UTF-8 or body over 64 KiB | `413`, `request_too_large` |
| Storage cannot complete the request | `503`, `store_unavailable` |

An optional `project_ids` array on POST supplies the scope. Omitted and empty are equivalent. UUID spelling is normalized and the set deduplicated and sorted. Retrying a turn uses the saved commits.

An optional `agent_selection` on POST supplies a complete `AgentSelection` with runtime, model, options, and optional profile provenance. When omitted, the Host resolves the Plan preference, then the general agent preference if its runtime supports Plan, then the operator default. The Host freezes the effective configuration with the turn and echoes an explicit selection on the accepted turn and subsequent reads. Replaying a submission returns that snapshot even if the catalog or defaults have since changed.

HTTP errors have one field: `{"code":"<error>"}`. UUIDs are case-insensitive and returned in lowercase. Each turn contains `request_id`, `status`, `user_text`, `assistant_text`, `error_code`, and `project_scope`. Accepted user text is stored verbatim. `status` is `running`, `completed`, `failed`, or `interrupted`. `assistant_text` starts empty and retains committed partial text. `error_code` is always serialized: null for running and completed; `host_interrupted` for interrupted; or one of `harness_unavailable`, `harness_auth_required`, `harness_failed`, `harness_timeout`, `reply_too_large`, or `project_unavailable` for failed.

On every turn `project_scope` is an array of `{"project_id":"…","name":"…","commit":null}` records in canonical order. At acceptance, names and IDs are durable; commits start null. Each commit becomes the full resolved object ID before exploration of that Project. Partial resolution is retained on failures and interruptions. A missing/unavailable selected checkout fails the turn with `project_unavailable` and its `error_project_id`; that optional field is absent on ordinary turns. Neither private registry keys nor checkout paths appear in turn scope. Existing rows and unscoped turns have `project_scope: []`; the health contract and protocol version stay at v1.

The transcript remains global and includes earlier exchanges of every scope. Only completed exchanges whose saved scope is a subset of the new selection are eligible as model history. Thus an unscoped follow-up never silently includes previously scoped evidence.

The Client fetches history after a compatible health check and polls every 500 ms while a turn is running. A disconnect never cancels execution or resubmits a prompt. After a lost response, refresh history before reusing the same ID for the same text and selection.

## Provider enablement

`GET /v1/agent-preferences` includes `disabled_agent_ids` when one or more runtimes are disabled. To toggle a runtime, send `PUT /v1/agent-preferences` with the current revision, a fresh request ID, the existing default and pins, and `"runtime_enablement":{"agent_id":"pi","enabled":false}`. This operation changes only enablement. It uses the same revision and replay rules as other preference updates.

Disabled runtimes remain visible in Providers and appear unavailable in the agent catalog. They cannot start new execution. Running attempts can finish. Setup, installation, and probes remain available. Saved defaults and profiles are retained so the user can replace the default or re-enable its runtime.

Pi uses the native RPC protocol of the installed CLI. Its probe reports `protocol_version: null` because it has no ACP handshake. Existing Pi ACP installation receipts remain readable, and new Pi setup starts with the runtime probe.

## Provider model preferences

`GET /v1/agents/{id}/model-preferences` returns `revision`, `hidden`, `favorites`, `order`, and `custom`. The lists use exact runtime model IDs. A fresh runtime has revision zero and empty lists. A `PUT` takes the same shape and returns the saved preferences at the next revision. A stale revision returns `409` so two Clients cannot silently overwrite each other's changes.

Visibility and order affect the model pickers. Hiding a model preserves existing selections, including the default agent. Codex, Pi, and Mistral Vibe accept custom IDs. The Host validates their form and membership in the saved preferences. The provider still has to accept the exact ID before a turn runs.

## Exploration (frozen wire contract; route not yet served)

Plan turn responses now serialize an additional `exploration_id` field. It is
explicitly `null` whenever no record is linked, including on scoped turns until
the Host implements Exploration persistence. A missing field from an older
Host decodes as null. No link is inferred from reply text. This does not change
submission identity, scope, transcript text, error behavior, or health v1.

The planned `GET /v1/explorations/{exploration_id}` route uses JSON with
`Cache-Control: no-store` and existing UUID normalization. It is not served by
this patch; there is no create, retry, list, or delete endpoint.

| Planned lookup result | Response |
| --- | --- |
| Known Exploration ID | `200`, Exploration record |
| Malformed ID | `400`, `{"code":"invalid_request"}` |
| Valid unknown ID | `404`, `{"code":"exploration_not_found"}` |
| Persistence error | `503`, `{"code":"store_unavailable"}` |

The Exploration record has exactly the wire fields `exploration_id`,
`request_id`, `status`, `findings_text`, `error_code`, `error_project_id`,
and `project_scope`. IDs use the existing UUID vocabulary; status, error
codes, and Project entries reuse Plan's wire types. The scope is canonical,
nonempty, and limited to eight selected Projects. Project commits are full
lowercase Git object IDs when pinned. The nullable errors and unresolved
commits serialize explicitly as `null`. Findings are visible answer text only
and retain committed partial text on failure or interruption. A Project failure
identifies an in-scope Project; other states do not carry a failure Project.

The future Client must validate all Exploration fields, including UUIDs, scope
and commit shape, status/error consistency, and failure Project membership.
Derived serde implements structural decoding, not these semantic checks; it
can decode a missing nullable field as `None`. See the
[shared fixture manifest](../../tests/fixtures/protocol/exploration/README.md)
for the precise rejection cases and
[the runtime plan](../plans/scoped-exploration-record.md) for the storage and UI
behavior still to be implemented.

## Verify reviewer chat

`GET /v1/missions/{id}/verify` exposes the public reviewer `run_id` (null before a review) alongside `review.review_id`. Use these IDs for the following JSON routes. All responses include `Cache-Control: no-store`.

- `GET /v1/missions/{id}/verify/reviews/{review_id}/runs/{run_id}/chat?after_sequence=<u64>&limit=<u32>` returns `{mission_id, build_id, review_id, run_id, can_send, messages, next_cursor}`. The default cursor is 0 and the default limit is 25. The limit must be positive and is capped at 100. Messages are in ascending run-local sequence order, strictly after the cursor. When more rows exist, pass the numeric `next_cursor` as `after_sequence`. Otherwise it is null. Re-read an open page for changes to an existing message.
- `POST /v1/missions/{id}/verify/reviews/{review_id}/runs/{run_id}/chat/messages` takes `{"request_id":"<uuid-v4>","text":"also check an expired token"}`. Send canonical lowercase UUIDv4 IDs and 1–8192 bytes of nonblank UTF-8, preserved exactly. A new write returns the message with 202. Retrying the same Verify chat request ID, target and text returns its current state with 200, even after the review closes. Changing text or target gives 409 `idempotency_conflict`.
- Each message has `sequence`, `request_id`, `text`, `status` (`queued`, `running`, `completed`, `failed`, `interrupted`), `reply_text` and nullable `error_code`. Reply text is the latest bounded reviewer transcript, including committed partial text. Verify's normal redaction rules apply. A completed check may report findings, not necessarily a pass.
- Errors use `{"code":"…"}`: 400 `invalid_request`, 413 `request_too_large` (text over 8 KiB or body over 64 KiB), 404 `mission_not_found` or `review_not_found` for unknown or mismatched IDs, 409 `stale_state` for ineligible or stale targets, 503 `store_unavailable`. Historical reviewer chats remain readable. Private supplemental IDs and Leader repair runs are not chat targets.

Only a current, unparked queued or running reviewer can accept a message. The Host rechecks its pinned inputs and serializes acceptance with verdict publication. Each accepted question gets a separate FIFO check on the same snapshot with the frozen reviewer. New checks cannot erase findings. A failed approved baseline script still produces immediate findings without model dispatch. A superseded review cannot approve a replacement.

A failed check blocks a pass. Use Verify Retry to authorize another attempt. After restart, inspect the interrupted message before explicitly authorizing Resume All. Both paths use a new execution ID and preserve the original chat association. Reading or replaying a POST never dispatches work. Neither messages nor replies authorize Merge.

## Mission board

`GET /v1/missions?view=board` returns `cards` and a nullable `next_cursor`. Results list delivery Missions first and setup Missions second, each in creation order. Pagination uses `limit` (1–100, default 50) and `after`. The regular Mission list response is available without the `view` parameter.

Each card contains `mission_id`, `title`, `projects` (Project IDs and names), `phase`, `column`, `status`, and `needs_attention`. Specify maps to `todo`, Build and Verify map to `in_progress`, and In Review and Done map to `in_review` and `done`. A Mission spanning multiple Projects still has one card. Status comes from the current lifecycle and approval records, so a merge conflict remains in `in_review` with status `merge_conflict`. The board is read-only and uses the existing Mission routes for actions.

## Chat transcript activity

On `GET /v1/missions/{id}/work-slices/{slice}/chat`, a Pi Worker reply can include `activity` alongside its text. The activity belongs to that reply generation and attempt. It contains `started_ms` and nullable `ended_ms` in Unix milliseconds, up to 64 ordered `calls`, and a `truncated` flag. The existing transcript pagination applies.

Each call contains a stable turn-local `ordinal`, a `kind`, an optional worktree-relative `path` represented as a string or null, and a `status`. Kinds are `read`, `edit`, `write`, `search`, `command`, and `other`. Status is `running`, `completed`, `failed`, or `interrupted`. The Host projects bounded metadata. It omits raw tool arguments, tool results, and provider reasoning. Text-only replies omit `activity`.

Plan and Specify turns use the same optional `activity` on `GET /v1/plan` and `GET /v1/missions/{id}/conversation`. For calls observed by the Sakti toolkit gateway, `name` is the catalog tool name and `path` is null. A completed call means the toolkit returned successfully. Any approval requested by that call still has its own lifecycle.

## Mission Leader messages

`GET /v1/missions/{id}/conversation` returns one chronological transcript across phases. `can_message_leader` is a Host-derived **phase** permission, not an idle flag. It is true in Specify and for the authorized Build in Build, Verify, In Review, and Done. Done chat receives the saved specification, history, and confirmed merge results with no lifecycle toolkit grant. A Client talking to an older Host may fall back to an editable Specify conversation only. A queued or running Leader turn separately blocks another send.

`POST /v1/missions/{id}/turns` accepts `{request_id, text, selection}` (UUIDv4, exact nonblank UTF-8 text up to 8 KiB, explicit selection or null to inherit the last selection; 64 KiB request). The Host checks the delivery gate, Build identity and lifecycle in the append transaction. A new turn returns 202. The same request returns its existing turn with 200 even after a phase change. Conflicting reuse and overlapping turns return 409 with `request_id_conflict` and `conversation_busy` respectively. An unbound conversation returns 409 with `mission_not_in_specify`. Cancellation at `/turns/cancel` requires its own request ID and the expected turn ID.

The Client saves drafts and unconfirmed requests locally by Mission and conversation. A retry reuses the original envelope; reopening never posts automatically. The Host resumes queued work, interrupts running turns without replay and keeps partial text. Once Build is authorized, even an earlier queued turn uses a read-only Leader snapshot. An accepted reply may finish after Verify closes. Prose never changes state. A turn accepted in an eligible delivery phase can receive the optional intervention capability below; older Specify turns, provider-generated prose, Worker messages and independent review never receive its authority.

### Leader-assisted Build preparation

The **Ask Leader** action submits a Leader message with an explicit `recovery_build_id`. The Host accepts it only for the Mission’s current failed or interrupted Build. The message runs with the recorded preparation states and error codes and, on a tool-capable transport, only the argument-free `retry_build_preparation` tool. The grant is tied to the running turn and the observed failure. A retry uses the existing approval and worktree preparation queue. A changed Build, cancelled turn, or intervening retry invalidates the grant.

### Leader-directed adjustments

On a tool-capable Leader transport, the Host may expose only `propose_leader_adjustment` for an accepted delivery message. Its exact object is `{affected_slice_ids, explanation, outcome}`; `outcome` is either `{kind:"supplemental", slices:SliceDeclaration[]}` or `{kind:"approval_required"}`. Affected IDs are unique (up to 64); a supplemental proposal needs at least one. Explanation is nonblank (2 KiB UTF-8), with at most 32 KiB for the whole object. IDs for the authorizing turn, Build or Worker attempts are not tool inputs. Messages remain conversational if this capability is unavailable.

`operation_id` is the durable Leader turn ID; the Host binds it to the exact original human request, conversation, pinned Build revision, phase, round, lifecycle version and affected attempt identities. An identical typed payload returns the existing receipt with its current state and nullable `published_round`; a changed proposal on the same operation conflicts. HTTP message replay still reuses the same turn, never a second invocation. Successful toolkit activity means a receipt was returned, not that work has shipped.

- `holding`: affected unfinished slices and dependents cannot dispatch or retry. Host cancellation waits for recorded stop/reap evidence. Integrated history stays in place. New declarations must preserve prerequisites and use only the affected, unmerged Projects. Unrelated work remains eligible; graph publication waits until it will not revoke an existing live Worker or integration lease. Already-completed output awaiting integration must settle normally before a new request can target it.
- `applied`: the supplemental graph entered the next Build round and uses normal scheduling, integration and Verify. During Verify and In Review the old review loses eligibility atomically, including any queued Verifier follow-up. The original conversation and evidence remain historical. In Review, a new human request for changes starts a fresh Verify window. Active, partially applied, and uncertain merges keep their existing recovery workflow. The subsequent review needs its own pass and the user still decides whether to Merge.
- `approval_required`: the Host records a delivery hold without changing the approved revision, scope, pins or Merge authority. Resume All cannot approve it. Changing those inputs requires a human decision. In Review, the tool returns `adjustment_requires_approval` and leaves the review state intact.
- `stale`: the retained hold no longer matches the Build or attempt identities. The scheduler will not silently retarget it. The Leader transcript shows the Host’s current receipt alongside any model text. After a Host restart, a parked adjustment crosses only the existing explicit Resume All barrier; no Leader prompt is replayed.

## Worker handoff

Use `GET /v1/missions/{id}/work-slices/{slice}/chat/handoff?attempt_id={attempt}` to read the assignment frozen when that attempt received its first run reservation. The receipt includes the Mission, Build, Work Slice, and attempt IDs. The handoff contains the slice objective and dependencies, approved requirements, specification revision and text, project appendix, and references for the Worker’s project. Each reference includes its pinned Git commit or snapshot digest and the approved text. The same audience rules apply to Worker prompts and the handoff view.

The endpoint returns `handoff: null` if the attempt has no saved assignment. It returns a missing-attempt error when the attempt belongs to another scope. Reading the receipt never reads a live checkout or claims work.

## Mission worktree files

`GET /v1/missions/{id}/projects/{project_id}/files` browses the current Build's ready worktree for that Project. For an Onboarding Mission it reads the Project's saved draft worktree. It returns `{paths, incomplete}` with tracked and unignored regular file paths present in the worktree. An Onboarding Mission without an active draft returns `worktree_not_ready`. A ready Build member stays browsable during a partial preparation failure. A Build that has yet to be authorized returns `build_not_found`. A member whose worktree is still being prepared or needs attention returns `worktree_not_ready`.

Supply an encoded relative path as `?path=...` to get `{source}` for a regular UTF-8 file up to 256 KiB. Invalid paths return 400. Files unavailable as text return 422 with `file_unreadable`. Git metadata and symlink traversal are excluded. Reads never change the checkout or wake the Leader.

## Mission Git

`GET /v1/missions/{id}/git` returns `{mission_id, projects, incomplete}`. Each Project has `{project_id, name, status, changes, workers}`. The Project worktree uses its approved Build base. Each current Worker uses its own pinned base and returns `{attempt_id, title, changes}`. Once the Host records an integration receipt, the integrated attempt is excluded from the Worker list. Superseded retry worktrees are excluded.

For an Onboarding Mission, the response includes `workflow: "onboarding"` and one Project with live changes from its saved draft. The Worker list is empty. Without an active draft, the Project reports `not_ready` with null changes.

Each non-null `changes` has the same `integrated`, `staged`, `unstaged`, and `untracked` sections as the per-Project diff. A Worker's `integrated` section represents its local commits. An unavailable Project or Worker has null `changes`, so other worktrees remain visible. The read shares a deadline and caps the number of Workers, entries, and patch bytes. The route is read-only and does not create incidents or wake the Leader.

## Mission scripts

`GET /v1/missions/{id}/scripts` lists each approved Project’s scripts, configured splits, and retained managed runs. A ready Project discovers scripts from the root `package.json` in its Mission worktree. The package manager is selected from `packageManager` or the worktree’s lockfile, with npm as the default. Configure a split with `"sakti":{"scriptGroups":{"App + Logs":["app:dev","app:logs"]}}` in that manifest.

`POST /v1/missions/{id}/scripts` accepts `{action, script_id}`. `run` reuses a live run or starts a new one. `restart` waits for the previous process to be reaped before starting another. `stop` ends the process and retains its output. `status` accepts an omitted `script_id` to list the Mission’s scripts, including idle ones. Each retained run includes its identity, state, and exit code when available.

Build and Worker grants expose these actions through `manage_script`. A Worker can read Mission status and control only scripts for its own Project. The Host resolves the command and working copy. Agent calls cannot provide shell text or a working directory. Managed output stays in memory for the most recent run of each script while the Host is running.

## Reconnect direction

Project-scoped Code Mode turns publish `index_preparing` followed by `index_ready`
on the conversation stream as the Host prepares the authorized source views.
Cancellation can end the turn during preparation. An index failure ends the turn
with `index_unavailable` before the model prompt is dispatched.

The live product protocol will deliver state updates and let a reconnecting Client recover from durable Host state. It must support reopening a conversation after the Client disconnects and reading the latest Mission state while work continues on the Host. Establish the reconnect and authentication contract when the first remote Client or Runner flow is implemented.

### Explicit workspace recovery (v1)

`GET /v1/workspace/recovery` lists interrupted work for the configured `onboarding`, `captain`, `leader`, `worker`, `verify`, `subagent` and `assessment` scopes. For example:
`{"items":[{"scope":"onboarding","mission_id":"<uuid>","attempt_id":"<uuid>","title":"API","state":"resumable","reason":null}]}`.
Items are ordered by `mission_id`, at most one per target. Onboarding and Leader use the Mission UUID; Captain uses its persistent Host-specific workspace UUID even with no Projects. For Worker, Verify, subagent and assessment, `mission_id` is the persisted logical recovery target UUID, **not** the enclosing Mission. Sibling targets remain distinct. `attempt_id` always denotes the interrupted physical attempt. Neither ID grants authority or directs Client navigation. A `blocked` item always has a human-facing reason.
Neither opening the workspace, refreshing this list, nor starting the Host dispatches a turn.

On an explicit click, send `POST /v1/workspace/recovery/resume-all` with
`{"request_id":"<uuid>","items":[{"scope":"onboarding","mission_id":"<uuid>","attempt_id":"<original uuid>"}]}`.
Use canonical lowercase v4 UUIDs. Only the exact, nonempty target set seen and approved is eligible.
The HTTP 200 receipt contains `request_id` and sorted `results`, each echoing the target plus
`outcome` (`resumed`, `blocked`, or `stale`) and `reason` (nonempty for blocked/stale, null for resumed).
Resumed means accepted, **not** completed. Preserve an unconfirmed request's exact ID and targets
for the next explicit retry; do not POST automatically. A confirmed replay returns the same receipt.
Duplicate target IDs (even across scopes), unknown request scopes or malformed IDs are 400; reuse of an ID for different targets is 409;
unconfirmed storage/service errors are 503. Request-level errors are JSON `{"message":"..."}`.
Both routes send `Cache-Control: no-store`; the POST body limit remains 32 KiB.
Role stores claim only the approved tuple (scope, logical ID, interrupted attempt), and commit their outcome and successor together. A stale or blocked target does not cancel other targets in the approved set. A store/transport failure leaves the exact request pending, even if an earlier target committed. Reopening or refreshing only reads; it cannot move a click to newly discovered attempts, reissue a confirmed effect or authorize merge.

For Workers, a request that never reached the runtime can be restarted when its original assignment still holds. After dispatch, Pi, Codex and managed Vibe Workers in Full Access with an explicit model and reasoning level can reopen their saved session following a verified timeout. The Host requires a reaped process, the same runtime, account and assignment, a clean worktree, and a saved result for each completed Code Mode script. It starts a continuation in the saved conversation. Vibe also requires a supported account profile and a settled snapshot with the exact IDs of the scripts recorded by the Host. A pending tool result, abandoned approval, or unconfirmed process blocks this path.

For Onboarding, Codex and Vibe follow-ups do not establish interrupted-turn replay safety. Only an explicitly authorized Pi continuation at a proven pre-offer boundary can restart the interrupted exchange. It requires positive evidence of reaping before both prompt delivery and tool access,
a matching runtime and credential profile, unchanged draft and permissions, and no recorded tool effects.
A pre-turn checkpoint alone is insufficient. An abandoned accepted reservation is not relaunched on startup.
Conversation history keeps its original `turn_id`; `continuation_ids` in chronological order address each
separate activity/context record. Done, cancelled, active and semantically rejected turns are not retried.
