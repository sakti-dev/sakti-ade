# Specify Iroh wire handoff

The [Specify wire slice](../../../../apps/host-blood/src/transport/specify_wire.blood)
serves the routes below against
[`Specify`](../../../../apps/host-blood/src/missions/specify/contract.blood). The
integration owner registers them in `iroh_dispatch`; the projections read only
the contract, so the same code serves the fake service in
`src/transport/__test__/specify_wire_tests.blood` and the SQLite coordinator.

Everything is a single newline-terminated reply: `{"status":<u16>,"body":…}`.
An error body is always `{"code":"…"}`.

| Route | Method | Seam | Statuses |
| --- | --- | --- | --- |
| `/v1/missions/{id}/turns` | POST | `specify_turn_wire` | 202 new, 200 replay, 400/409/413/422/503 |
| `/v1/missions/{id}/conversation` | GET | `specify_conversation_read` | 200, 404, 405, 503 |
| `/v1/missions/{id}/specification` | GET | `specify_specification_read` | 200, 404, 405, 503 |
| `/v1/missions/{id}/specification/approval` | POST | `specify_approval_wire` | 200, 400, 409, 503 |
| `/v1/chat-stream/specify/{id}` | GET | `specify_activity_read` | 200, 400, 404, 405, 503 |

Each seam answers `404 unknown_request` when the path is not its own, so the
dispatcher can chain them in any order after the shared `/v1/missions/` prefix.

## Parity examples

Fixture identity used below: mission `11111111-1111-4111-8111-111111111111`,
request `22222222-2222-4222-8222-222222222222`, project
`aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa`. A queued turn has empty
`assistant_text` and `error_code:null`; the reference always emits the null.

New turn — `POST /v1/missions/{id}/turns`, first time:

```json
{"request_id":"22222222-2222-4222-8222-222222222222","text":"Draft the session token spec."}
```

```json
{"status":202,"body":{"request_id":"22222222-2222-4222-8222-222222222222","user_text":"Draft the session token spec.","assistant_text":"","status":"queued","error_code":null}}
```

The identical body again is the replay: same `body`, `200` instead of `202`.
A different `text` under the same `request_id`:

```json
{"status":409,"body":{"code":"request_id_conflict"}}
```

Conversation — `GET /v1/missions/{id}/conversation`:

```json
{"status":200,"body":{"mission_id":"11111111-1111-4111-8111-111111111111","can_message_leader":true,"turns":[{"request_id":"22222222-2222-4222-8222-222222222222","user_text":"Draft the session token spec.","assistant_text":"I will propose one revision.","status":"completed","error_code":null}],"cursor":7}}
```

`cursor` is the Mission head the activity subscription replays from, the same
meaning it has in the Plan and Onboarding activity reads.

Saved revision — `GET /v1/missions/{id}/specification`:

```json
{"status":200,"body":{"mission_id":"11111111-1111-4111-8111-111111111111","current":{"revision":3,"proposal":{"markdown":"# Session tokens\n\nIssue one token per login.\n","projects":["aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"],"deliverables":[{"id":"result-a","title":"Session tokens","project_id":"aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa","requires":[],"reference_ids":[]}]},"confirmed":false},"approved_revision":null}}
```

Before the first saved revision both `current` and `approved_revision` are
`null`, not omitted.

Approval — `POST /v1/missions/{id}/specification/approval`:

```json
{"revision":3}
```

```json
{"status":200,"body":{"revision":3,"proposal":{"markdown":"# Session tokens\n\nIssue one token per login.\n","projects":["aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"],"deliverables":[{"id":"result-a","title":"Session tokens","project_id":"aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa","requires":[],"reference_ids":[]}]},"confirmed":true}}
```

Repeating the same revision returns the same body with `200`. A revision the
review no longer holds:

```json
{"status":409,"body":{"code":"stale_revision"}}
```

`revision` `0` is `400 invalid_request`. After confirmation the specification
read reports `"approved_revision":3` and `"confirmed":true`.

Activity — `GET /v1/chat-stream/specify/{id}`, and `?before=2` for an older page:

```json
{"status":200,"body":{"cursor":3,"before":null,"events":[{"seq":1,"scope":"specify","id":"11111111-1111-4111-8111-111111111111","turn_id":"22222222-2222-4222-8222-222222222222","ts_ms":1001,"event":{"type":"text_delta","delta":"one token"}}]}}
```

One of the three committed events is shown.

`before` echoes the exclusive upper bound the page was read behind (`2` for
`?before=2`, `null` for the head page). A `before` that is not a `u64` is
`400 invalid_request` rather than a silent first page. The page size is
`ACTIVITY_PAGE_LIMIT` (100), shared with the other activity scopes.

## Error codes

| Code | Status | Source |
| --- | --- | --- |
| `invalid_request` | 400 | blank text, empty request id, malformed body or cursor, zero revision |
| `unknown_request` | 404 | path is not this route |
| `unknown_mission` | 404 | `UnknownMission` |
| `method_not_allowed` | 405 | wrong method for the path |
| `request_id_conflict` | 409 | `RequestIdConflict` |
| `turn_in_progress` | 409 | `Busy` |
| `stale_attempt` | 409 | `StaleAttempt` |
| `stale_revision` | 409 | `StaleRevision` |
| `wrong_phase` | 409 | `WrongPhase` |
| `request_too_large` | 413 | text over 8192 bytes |
| `recovery_unsupported` | 422 | `recovery_build_id` present |
| `store_unavailable` | 503 | `StoreUnavailable` |

## Narrower than the Rust router

- A turn is identified by `request_id`: the contract `Turn` has no Host
  `turn_id`, `origin`, `selection`, or `activity`.
- No `POST .../turns/cancel`; the contract has no cancel operation.
- `recovery_build_id` is refused (`422 recovery_unsupported`) rather than acted
  on; Build preparation is a later slice.
- The conversation body has no `conversation_id` or `default_selection`; it
  adds `cursor`.
- Approval carries `revision` only. The reference idempotency key is an
  operation `request_id`; here the revision is the replay key, and a stale
  approval answers `{code:"stale_revision"}` without the current specification
  body (the reference returns `specification_conflict` plus the specification).
  The client re-reads `GET .../specification` before retrying.
- Not served: `PUT .../specification`, reference preview, referenced revisions,
  orchestration submission. A proposal is saved by the turn runner through
  `Specify.propose`, not by a client route.
- No reply carries a checkout, worktree, draft, or absolute path: no
  contract field holds one, and the test pins that by scanning every body.
