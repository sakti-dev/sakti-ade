# Project → Plan wire sequence

What a rewritten UI sends and receives for the first Project → Plan flow,
in the order it needs it. The [Rust contract](../architecture/protocol.md#global-plan)
stays authoritative for validation, idempotency, and public fields; this
document records the sequence, the concrete envelopes, and which of them the
Blood Host serves today.

The Plan routes and durable subscription are available on the standalone
Blood Host with a prepared Plan database. The integration harness exercises
them with fake ACP. See [Status](#status) and [Integration gaps](#integration-gaps).

## Envelope

One Iroh stream carries one request. The request names the method and path;
`body` is the JSON payload when the route takes one.

```json
{"method":"GET","path":"/v1/projects"}
```

```json
{"method":"POST","path":"/v1/projects","body":{"path":"/work/sakti"}}
```

Every reply is one envelope: a numeric `status` and a JSON `body`. Route
errors carry one field, `{"code":"<error>"}`.

```json
{"status":200,"body":{"projects":[]}}
{"status":422,"body":{"code":"invalid_checkout"}}
```

Health is the literal bytes `health` and answers the HTTP health body
unchanged, without the status/body wrapper:
`{"protocol_version":1,"status":"ok"}`. An unknown path answers
`{"status":404,"body":{"code":"unknown_request"}}`; a known path with the
wrong method answers `405 method_not_allowed`.

Subscription frames are a different stream shape: they are the activity
envelope, not a request reply. See [Subscribe](#5-subscribe-by-cursor).

## Status

| Exchange | Blood over Iroh | Contract |
| --- | --- | --- |
| Health | Served | [`protocol.md`](../architecture/protocol.md) |
| `GET /v1/projects` | Served | [Local Project registry](../architecture/protocol.md#local-project-registry) |
| `POST /v1/projects` | Served | Same |
| `POST /v1/plan/turns` | Served with Plan configured | [Global Plan](../architecture/protocol.md#global-plan) |
| `GET /v1/plan` | Served with Plan configured | Same |
| Subscribe `plan/captain` | Durable with Plan configured, fixture otherwise | [Chat activity stream](../architecture/protocol.md#chat-activity-stream) |

The public registry fields the Project step below uses are already covered
by the [parity harness](../../apps/host-blood/tests/projects_parity.py)
against the Rust Host; that harness is unchanged by Plan work.

## 1. Health

Open with the health probe before any Plan request, exactly as the HTTP
Client does. A version-1 answer means the Plan shapes below are usable.

```json
{"protocol_version":1,"status":"ok"}
```

## 2. List Projects

```json
{"method":"GET","path":"/v1/projects"}
```

```json
{"status":200,"body":{"projects":[{"project_id":"aa0aaaaa-1111-4111-8111-111111111111","name":"sakti","root_path":"/work/sakti"}]}}
```

A fresh Host answers with an empty list, which the UI shows as "no Projects
yet": `{"status":200,"body":{"projects":[]}}`. The order is the registry's
own; the UI may present it as-is. A storage failure is
`{"status":503,"body":{"code":"store_unavailable"}}`.

## 3. Select a Project

Selection is local UI state: nothing is sent to select. The chosen
`project_id` becomes an entry in a Plan submission's `project_ids`.

Opening a folder the registry does not know registers it first, and the
reply supplies the id:

```json
{"method":"POST","path":"/v1/projects","body":{"path":"/work/sakti"}}
```

```json
{"status":201,"body":{"project_id":"aa0aaaaa-1111-4111-8111-111111111111","name":"sakti","root_path":"/work/sakti"}}
```

A replay of the same checkout answers `200` with the Project it already
holds and `created == false` semantics on the Host side, so a revalidated
recent Project keeps its id, name, and root. Errors are
`400 invalid_request` (non-absolute path), `422 invalid_checkout` (not a
readable Git working tree with a resolvable HEAD), and
`503 store_unavailable`.

## 4. Submit a Plan turn

```json
{"method":"POST","path":"/v1/plan/turns","body":{"request_id":"6f1c2b1e-9d3a-4c7e-8a2f-1b2c3d4e5f60","text":"Summarize both checkouts","project_ids":["bb1bbbbb-2222-4222-8222-222222222222","aa0aaaaa-1111-4111-8111-111111111111"]}}
```

The accepted turn answers `202`. The scope comes back in canonical ID
order even though the request listed it the other way, and it carries
public identity only: the checkout root and the Git common directory never
appear.

```json
{"status":202,"body":{"request_id":"6f1c2b1e-9d3a-4c7e-8a2f-1b2c3d4e5f60","status":"running","user_text":"Summarize both checkouts","assistant_text":"","error_code":null,"project_scope":[{"project_id":"aa0aaaaa-1111-4111-8111-111111111111","name":"sakti","commit":null},{"project_id":"bb1bbbbb-2222-4222-8222-222222222222","name":"sakti-docs","commit":null}],"exploration_id":null}}
```

`error_code` is always present and null while running or completed; absence
of `error_project_id`, `agent_selection`, `runtime_operation_id`, and
`activity` means "not applicable", not "empty".

Retry is safe by `request_id`. Resend the identical request after a lost
reply: the same id, exact text, canonical scope, and agent selection answer
`200` with the turn's current state and start nothing.

```json
{"status":200,"body":{"request_id":"6f1c2b1e-9d3a-4c7e-8a2f-1b2c3d4e5f60","status":"completed","assistant_text":"Both checkouts share one remote.","error_code":null,"project_scope":[{"project_id":"aa0aaaaa-1111-4111-8111-111111111111","name":"sakti","commit":"3f9c2a7e5b1d4c8a9e0f2b3c4d5e6f708192a3b4"},{"project_id":"bb1bbbbb-2222-4222-8222-222222222222","name":"sakti-docs","commit":"7a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d"}],"exploration_id":null}}
```

A commit is null until that Project is explored, so a `running` turn shows
nulls and a completed turn shows the resolved object IDs.

Submission errors, in the order acceptance checks them:

| Answer | When |
| --- | --- |
| `400 invalid_request` | Non-JSON or malformed body, non-UUIDv4 request id, blank text, a malformed Project id, or more than eight distinct Project ids |
| `409 request_id_conflict` | Same id with different text, scope, or agent selection |
| `409 turn_in_progress` | New id while another turn runs; duplicate ids are checked first |
| `413 request_too_large` | Text over 8 KiB UTF-8 or body over 64 KiB |
| `422 unknown_project` | A well-formed Project id the registry does not hold |
| `422 agent_selection_unavailable` | Selected runtime, model, profile, or option is unavailable |
| `503 store_unavailable` | Storage could not complete the request |

```json
{"status":422,"body":{"code":"unknown_project"}}
{"status":409,"body":{"code":"request_id_conflict"}}
```

A disconnect never cancels execution or resubmits a prompt. After a lost
reply, refresh history before reusing the same id for the same text and
selection.

## 5. Read the transcript

```json
{"method":"GET","path":"/v1/plan"}
```

The snapshot returns turns in durable submission order, plus the selections
the Host would use for the next turn without a per-message override.

```json
{"status":200,"body":{"turns":[{"request_id":"6f1c2b1e-9d3a-4c7e-8a2f-1b2c3d4e5f60","status":"completed","user_text":"Summarize both checkouts","assistant_text":"Both checkouts share one remote.","error_code":null,"project_scope":[{"project_id":"aa0aaaaa-1111-4111-8111-111111111111","name":"sakti","commit":"3f9c2a7e5b1d4c8a9e0f2b3c4d5e6f708192a3b4"}],"exploration_id":null}],"models":{"scoped":{"configuration":{"agent_id":"pi","model":"default","options":{}},"profile_id":null},"unscoped":{"configuration":{"agent_id":"pi","model":"default","options":{}},"profile_id":null}}}}
```

While a turn runs, the UI polls this route every 500 ms. It replaces the
whole transcript, so no cursor is needed for history; cursors belong to the
live stream below. Opening Plan itself never requires a Project: turns with
`project_scope: []` are the normal unscoped history.

## 6. Subscribe by cursor

Live assistant text arrives on a subscription stream. The subscribe request
is the existing shape:

```json
{"type":"subscribe","scope":"plan","id":"captain","after_seq":7}
```

Each frame is one activity envelope, not a status/body reply:

```json
{"seq":8,"scope":"plan","id":"captain","turn_id":"6f1c2b1e-9d3a-4c7e-8a2f-1b2c3d4e5f60","ts_ms":1730000000123,"event":{"type":"text_delta","delta":"Both checkouts"}}
```

Start with the cursor from the last frame already applied, and advance only
after applying a frame. A duplicate `seq` is discarded; the stream can
replay a frame the client already has. Text deltas committed before the
subscription may be coalesced, so a cursor gap is not by itself an error.

## 7. Resync

A cursor ahead of the Host's head, or history the Host can no longer
replay, ends the stream with a terminal frame:

```json
{"seq":12,"scope":"plan","id":"captain","turn_id":"","ts_ms":0,"event":{"type":"resync_required","reason":"cursor ahead of head"}}
```

The `reason` is informational; the fixture-backed transport words it
`cursor ahead of fixture` today, and the durable adapter will name its own
cases.

The client then reloads `GET /v1/plan`, keeps the last applied `seq` only if
the reload proves it is still valid, and resubscribes with the head cursor
the reload reports. A Host restart is the usual cause: committed sequence
watermarks survive it, in-memory replay does not.

## Project selection rules

[`selection.blood`](../../apps/host-blood/src/projects/selection.blood)
owns the rules Plan acceptance applies to `project_ids`, and its focused
tests cover them.

- `normalize` rejects a non-canonical UUID spelling, lowercases each id,
  sorts the set, deduplicates it, and permits at most eight distinct ids.
- `resolve` runs normalization, then reads the registry once. An empty
  scope answers `[]` **without** reading the registry, so an unscoped Plan
  turn cannot fail because the Project Store is unavailable.
- The answer is public identity, `{project_id, name}`, in canonical id
  order. The registry's row order and its private keys — canonical checkout
  root and Git common directory — never reach a turn.
- Only well-formed ids the registry does not hold are `unknown_project`.
  Malformed ids and over-limit selections are `invalid_request` before the
  registry is read, and an unreadable registry is `store_unavailable`.

One deliberate difference from the Rust Host: `std.Uuid.parse` accepts the
canonical 8-4-4-4-12 form only, while `Uuid::parse_str` also tolerated
hyphenless, braced, and URN spellings. Those now answer `invalid_request`.
If byte-exact parity for non-canonical input is required, the Host must
normalize those spellings before validation; the UI should send canonical
lowercase text generated from the registered id.

## Integration gaps

- The Plan snapshot includes the journal cursor from the same database view
  as the turns. The Rust HTTP snapshot has an optional `models` field and no
  cursor. Provider discovery and preferences still need to be ported.
- Project scope contains canonical IDs and names. The first slice stores
  null commits and leaves checkout evidence gathering for later.
- If a new request arrives while a turn is running and the requested
  selection is unavailable, Blood reports `agent_selection_unavailable`
  first. The Rust Host reports `turn_in_progress` first. Duplicate request
  IDs are resolved before either check.
- Startup uses an isolated, prepared Plan database. Production migration and
  a credentialed provider run still need verification.
