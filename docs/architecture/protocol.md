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

## Mission board

`GET /v1/missions?view=board` returns `cards` in Mission creation order and a nullable `next_cursor`. It uses the existing Mission list pagination with `limit` (1–100, default 50) and `after`. The regular Mission list response is available without the `view` parameter.

Each card contains `mission_id`, `title`, `projects` (Project IDs and names), `phase`, `column`, `status`, and `needs_attention`. Specify maps to `todo`, Build and Verify map to `in_progress`, and In Review and Done map to `in_review` and `done`. A Mission spanning multiple Projects still has one card. Status comes from the current lifecycle and approval records, so a merge conflict remains in `in_review` with status `merge_conflict`. The board is read-only and uses the existing Mission routes for actions.

## Chat transcript activity

On `GET /v1/missions/{id}/work-slices/{slice}/chat`, a Pi Worker reply can include `activity` alongside its text. The activity belongs to that reply generation and attempt. It contains `started_ms` and nullable `ended_ms` in Unix milliseconds, up to 64 ordered `calls`, and a `truncated` flag. The existing transcript pagination applies.

Each call contains a stable turn-local `ordinal`, a `kind`, an optional worktree-relative `path` represented as a string or null, and a `status`. Kinds are `read`, `edit`, `write`, `search`, `command`, and `other`. Status is `running`, `completed`, `failed`, or `interrupted`. The Host projects bounded metadata. It omits raw tool arguments, tool results, and provider reasoning. Text-only replies omit `activity`.

Plan and Specify turns use the same optional `activity` on `GET /v1/plan` and `GET /v1/missions/{id}/conversation`. For calls observed by the Sakti toolkit gateway, `name` is the catalog tool name and `path` is null. A completed call means the toolkit returned successfully. Any approval requested by that call still has its own lifecycle.

## Reconnect direction

The live product protocol will deliver state updates and let a reconnecting Client recover from durable Host state. It must support reopening a conversation after the Client disconnects and reading the latest Mission state while work continues on the Host. Establish the reconnect and authentication contract when the first remote Client or Runner flow is implemented.
