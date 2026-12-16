# Shared Chat Phase 0 contract

This freezes the seam for the [Shared Chat Window plan](shared-chat-window.md). The executable TypeScript shapes are in [contracts/chat.ts](../../contracts/chat.ts). [Shared fixtures](../../tests/fixtures/protocol/shared-chat) are synthetic examples of the target projection. Existing transports remain authoritative until the read projection is implemented. No route is mounted by this milestone.

## Current sources and adapter keys

| Surface | Source on the existing Host | Mapping before the shared feed exists |
| --- | --- | --- |
| Captain | [Plan snapshot and send](../../crates/protocol/src/plan.rs), [proposal routes](../../apps/host/src/missions/approval/http.rs) | One global conversation for this Host. Turn identity is Plan `request_id`. Preserve it for proposals and send replay. Proposal identity is `proposal_id`; the card carries the confirmed revision. Observe proposals from the domain, not from mounted rows. |
| Specify | [Mission conversation and specification routes](../../apps/host/src/missions/specify/http.rs), [Specify wire](../../contracts/specify.ts) | Conversation uses the Mission conversation ID and stable `turn_id`. Approval-origin opening turns can have a null request ID. Prefer the conversation result, with the stored approval attempt as a fallback keyed to the same logical opening turn. A revision card names the real Mission and published revision. |
| Mission lifecycle | [Build](../../apps/host/src/missions/build/http.rs), [Verify](../../apps/host/src/missions/verify/http.rs), [merge and repair](../../apps/host/src/missions/merge/http.rs) | Reuse the Mission conversation across phases. Feed lifecycle checkpoints from the recorded Build, Verify and merge outcome. Use conversation-level cards if no durable turn link exists. Preserve the lifecycle version for review or repair. |
| Worker | [Worker chat routes](../../apps/host/src/workers/chat/http.rs), [Worker wire](../../apps/host/src/workers/chat/wire.rs), [permission decisions](../../apps/host/src/worker_execution/http.rs) | A fixed Mission, Work Slice and attempt is one conversation. Pair message sequence and reply generation using the explicit link. Give a startup reply with no message its own turn. Record attempt permission actions only where the Host supplies a valid decision target. |
| Exploration | [Exploration contract](scoped-exploration-record.md) | Use the durable linked Exploration ID. Child activity belongs to the Exploration when the Host supplies its evidence. |

Phase 1 can project plain turns and real cards from these APIs using the same Client model. Snapshot cursors are exclusively a Host feed concept. Legacy adapters use their current poll or paging mechanism and do not fabricate feed cursors.

## Read feed v1

Reserve `GET /v1/chat` for the additive read-only projection shipped with Phase 4. Existing roles continue using their current writes. JSON and `Cache-Control: no-store` follow the [protocol conventions](../architecture/protocol.md).

| Query | Result |
| --- | --- |
| `scope=captain` | Latest Captain snapshot. |
| `scope=mission&mission_id=<uuid>` | Latest Mission conversation snapshot. |
| `scope=worker&mission_id=<uuid>&slice_id=<uuid>&attempt_id=<uuid>` | Latest snapshot for one explicit Worker attempt. Resolve the current attempt through existing Mission/Worker APIs before requesting it. |
| Any scope plus `before=<opaque cursor>` | Older complete turns in chronological order. Preserve original turn/part IDs and positions. |
| Any scope plus `after=<opaque cursor>` | A page of ordered `ChatUpdate` records, with the returned cursor and `has_more`. |
| Any scope plus `limit=N` | Positive integer up to 80. In snapshot mode counts turns; in changes mode counts updates. Default 40. The byte cap can end a page earlier. |

Use exactly the query keys required by the selected scope. `before` and `after` are mutually exclusive. Cursors are opaque, bound to version, scope, conversation identity and cursor mode. Cross-scope or malformed cursors and unexpected queries return `400 invalid_request`; missing/mismatched resources return `404 conversation_not_found`. A well-formed cursor outside retained history returns `409 cursor_expired`; a read failure returns `503 store_unavailable`. The body is `ChatReadError`. An expired cursor triggers one fresh snapshot; it never replays a mutation.

### Identity, ordering and recovery

- `conversation_id`, turn IDs and part IDs are opaque stable strings, owned by the projection. Parent/child relationships exist only inside the same conversation and turn. An anchored part has a non-null `turn_id`; a conversation-level checkpoint has null `turn_id` and appears after the chronological turns, ordered by its own order value. An ID never changes parent or kind during its lifetime. Use UUIDs or deterministically namespaced durable IDs internally.
- `order` is positive and immutable within its scope (turns per conversation, parts per turn or checkpoint lane). The first observed position survives later status updates and historical paging. Tool starts and results use the same part ID. Revisions to a pending card replace its state and actions at the same position. Stale/deleted requests become inert. Historical approval and failed references remain readable.
- `seq` is a positive, safe-integer sequence of committed projection changes per conversation. A turn or part upsert replaces the complete object. Upserts are published only after persistence, in the same transaction or from a durable replayable outbox. An upsert cannot refer to a parent unavailable in the Host projection. A client with an unloaded old parent can retain its latest update until the parent is paged in. Older history may not overwrite a newer observed object.
- A latest snapshot reads the visible data and the high-water cursor consistently. An older-page response retains the initial observation fence encoded in its `before` cursor. The Client merges older rows by identity, and never replaces its live cursor with the older page’s cursor. A changes page begins immediately after its supplied cursor. Apply newer sequence entries once and ignore duplicates or stale responses. A forward gap triggers rehydration. An empty changes page preserves its incoming cursor and returns `has_more: false`. Apply a validated whole response or keep the last verified state.
- Stream Markdown through whole-part upserts and coalesce intermediate deltas as needed. Switching pages or losing the connection does not end a turn. On terminal state every retained text part for that turn has `streaming: false`. Null timestamps mean unknown. Use Host-recorded UTC timestamps and derive durations only from verified timing. A missing field never enables an action.
- Bound serialized pages to 1 MiB and a projected turn with its parts to 512 KiB so a page can always advance. Preserve the existing 32 KiB reply bound. Cap serialized tool input and result at 16 KiB each after redaction; omit unsafe or oversize fields and set `details_truncated`. Bound nested part depth to 8. Emit one bounded notice when a turn exceeds the activity budget; preserve its reply and authoritative terminal state. Cap the projected payload before persistence and again at the public read boundary. Existing private evidence and runtime logs remain separate.
- Unknown wire part kinds are mapped to `unsupported` by the parser using validated identity fields and no actions. Malformed known parts fail validation. Unknown capabilities are ignored. All known v1 capability flags are required, and default false when projected from an older transport that cannot report them.

## Action interface and authority

The Client presentation model lives in `apps/client/src/domains/chat/model.ts`. `ChatWindowProps` takes `snapshot: ChatSnapshot` (or the Client’s accumulated projection with the same row shapes), `composer?: JSX.Element`, `loadOlder?: () => void`, `onReference(reference: ChatReference): void`, and `onAction(partId: string, action: ChatAction): void`. Keep focus, local disclosure state and follow-latest at the window/timeline seam. A domain can add product-specific empty-state content in its wrapper. Keep send, draft, cancel, finish, and any retry callback in the role’s composer adapter rather than inferring those operations from an activity row.

Action descriptors are declarative. They carry IDs and expected revisions or lifecycle versions, and never arbitrary URLs, shell commands, or callbacks from the wire. Pending requests list only supported action options. Non-actionable or settled parts expose an empty actions list. Open file references use validated Project-relative paths at the supplied revision. Open Build and merge actions navigate to the existing review with confirmed pins, review preconditions and explicit user action.

| Action | Owner and confirmation |
| --- | --- |
| Approve proposal or specification | Mission adapter. Use the existing approval request and its explicit revision or readback. The verified Host response or authoritative refetch settles the card. |
| Open Build review, merge review, or merge repair | Mission navigation. Review and actual writes still use the existing lifecycle checks and Host receipts. A partial merge stays in review. |
| Respond to permission | Worker adapter. Current route maps option IDs `allow` and `deny` to its decision field. An accepted receipt means pending application; use the durable permission state to show the decision. No forwarding to another attempt. |
| Answer question | Reserved until a role has a validated reply transport. v1 carries structured choice IDs. Host capability remains false where no supported question route exists. Normal text questions still work through the composer. |

For uncertain mutations, retry the exact request identity and payload through the domain’s existing rules. Revalidate stale revisions or permissions before offering any different request. Never parse a model’s Markdown, a tool’s prose, or a client-supplied event as authorization.

## Provider audit at implementation baseline

The shared [RunEvent](../../crates/runtime-contract/src/lib.rs) publishes visible `TextDelta` only. [WorkerEvent](../../apps/host/src/worker_execution/mod.rs) publishes visible text plus permission/control signals on applicable paths. Provider frame recognition below means the Host can inspect a documented seam; it is not a supported Client capability.

| Provider | Captain / Specify / Verify seams | Worker seams and gap |
| --- | --- | --- |
| Codex | The [client turn parser](../../apps/host/src/harnesses/providers/codex/client/turn.rs) recognizes reasoning frames separately and publishes visible text. No raw reasoning or permission action is exposed by this feed. Allow only explicitly displayable summaries in future projections. | [Worker native turn handling](../../apps/host/src/harnesses/providers/codex/worker/mod.rs) tracks tools for protocol and grants. Full-access execution alone proves neither an interactive permission flow nor a durable tool timeline. |
| Pi | [Shared RPC](../../apps/host/src/harnesses/providers/pi/session.rs) streams text and checks tool admission, then extracts visible text chunks at completion. Tool-call or thinking event names alone do not authorize publishing their payloads. | [Worker RPC](../../apps/host/src/harnesses/providers/pi/worker/rpc.rs) sees thinking and tool update boundaries with private data discarded. [Managed permissions](../../apps/host/src/harnesses/providers/pi/worker/permissions.rs) can produce validated requests when applicable. Preserve this separate authority lane. |
| Vibe | [Shared ACP session](../../apps/host/src/harnesses/acp/session.rs) forwards text and conditionally dispatches registered tools. Persisted Sakti proposals are separate from the text channel. | [Worker ACP](../../apps/host/src/harnesses/providers/vibe/worker/mod.rs) recognizes thought/tool updates in frames but drops them from the visible text stream. Enable sanitized parts independently after validating associations. |
| Antigravity | Shared ACP paths expose visible text for enabled roles. Model configuration and role readiness remain owned by the active provider adapter. | [Worker ACP](../../apps/host/src/harnesses/providers/antigravity/worker/acp.rs) tracks tool IDs and permission evidence on applicable paths. Readable tool JSON and thinking require dedicated, validated projection before enabling them. |

The provider/role capability check belongs with live Host evidence. Pin fixture acceptance to the adapter and runtime route used by the test. Raw thoughts, credentials, hidden instructions, authorization tokens, and arbitrary stderr are outside the public projection for every provider. Any compact notice requires an actual compaction event with safe, public details. None of these decisions requires changing runtime permission policy.

## Parallel ownership and integration

| Track | Assigned files and boundaries |
| --- | --- |
| Contract/integration | Own `contracts/chat.ts`, fixtures, export registration, protocol crate wiring, and final shared Client/Host entry points. Change the frozen schema only by updating both implementations and fixtures together. |
| Shared Client rendering | Own new `apps/client/src/domains/chat/model.ts`, `components/ChatWindow.tsx`, `components/ChatTimeline.tsx`, `components/ChatTurn.tsx`, and `parts/`. Consume fixtures. Reuse `ChatMarkdown.tsx`. |
| Captain/Specify and Mission cards | Own role projections in `apps/client/src/domains/captain/` and `apps/client/src/domains/mission/specify/`. Own new card renderers/hooks in `apps/client/src/domains/mission/proposals/` and Mission lifecycle adapters. Coordinate deletion of the replaced components with integration owner. |
| Worker and workspace | Own new `apps/client/src/domains/workers/chat/` and Work Slice tab integration. The integration owner makes shared `WorkspacePage.tsx`, toolbar and navigation edits. Use fixture views until contracts are wired. |
| Host read model | Own new `apps/host/src/conversations/` and the corresponding protocol wire module, with migrations coordinated through the central database owner. Reuse durable stores and recorded identities. |
| Provider event capture | Own provider directories under `apps/host/src/harnesses/providers/` and their tests. The integration owner coordinates changes to `crates/runtime-contract` and Worker events. |

First merge the contract/fixtures. Start shared rendering and Mission cards from them in parallel. Worker adapter can independently consume its current Host endpoints. Host feed and provider capture can then proceed against frozen events and fixtures while Client builds the activity renderers. The integration owner runs the first composed acceptance in the [delivery batches](shared-chat-window.md#delivery-batches).
