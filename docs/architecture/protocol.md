# Client–Host protocol

The Client performs a versioned health check before opening global Plan. The Rust wire types and constants live in `crates/protocol`. The TSX Client validates the JSON response in `apps/client/src/host-connection.ts`. Update both sides and their contract tests together when the wire format changes.

| Item | Contract |
| --- | --- |
| Endpoint | `GET http://127.0.0.1:47735/v1/health` |
| Success | HTTP 200, `Content-Type: application/json` |
| Body | `{"protocol_version":1,"status":"ok"}` |
| Unknown path | HTTP 404 |
| Startup diagnostic | Invalid address and bind failure exit nonzero |

Host listens on `127.0.0.1:47735` by default. `SAKTI_HOST_ADDR` overrides it with a numeric loopback socket address, including an IPv6 loopback address. Port `0` lets the OS select a port. A successful bind produces a JSON log record on stderr with `.fields.event` set to `host_started` and `.fields.address` set to the effective address. The Client probes the fixed default endpoint.

The Client shows **Host connected** on a valid HTTP 200 response for protocol version 1. A transport error or non-200 response shows **Host unavailable**. An invalid or unrecognized payload shows **Invalid Host response**. A valid payload with a different protocol version shows **Incompatible Host version**. **Check again** repeats the probe.

## Global Plan

Plan is local to one Host data directory. It does not take a Project ID or a repository root. The Plan routes are JSON and use `Cache-Control: no-store`. The health payload and version remain unchanged.

| Request | Result |
| --- | --- |
| `GET /v1/plan` | `200` with `{"turns":[]}` for fresh storage, otherwise turns in durable submission order |
| `POST /v1/plan/turns` with `{"request_id":"<uuid-v4>","text":"<message>"}` | `202` with the durably accepted running turn |
| Repeat the same ID and exact text | `200` with that turn's current state; no additional execution |
| Repeat an ID with different text | `409`, `request_id_conflict` |
| Submit a new ID while a turn runs | `409`, `turn_in_progress`; duplicate IDs are checked first |
| Non-JSON or malformed body, invalid ID, or blank text | `400`, `invalid_request` |
| Text over 8 KiB UTF-8 or body over 64 KiB | `413`, `request_too_large` |
| Storage cannot complete the request | `503`, `store_unavailable` |

HTTP errors have one field: `{"code":"<error>"}`. UUIDs are case-insensitive and returned in lowercase. Each turn contains `request_id`, `status`, `user_text`, `assistant_text`, and `error_code`. Accepted user text is stored verbatim. `status` is `running`, `completed`, `failed`, or `interrupted`. `assistant_text` starts empty and retains committed partial text. `error_code` is always serialized: null for running and completed; `host_interrupted` for interrupted; or one of `harness_unavailable`, `harness_auth_required`, `harness_failed`, `harness_timeout`, `reply_too_large` for failed.

The Client fetches history after a compatible health check and polls every 500 ms while a turn is running. A disconnect never cancels execution or resubmits a prompt. After a lost response, refresh history before reusing the same ID for the same text.

## Reconnect direction

The live product protocol will deliver state updates and let a reconnecting Client recover from durable Host state. It must support reopening a conversation after the Client disconnects and reading the latest Mission state while work continues on the Host. Establish the reconnect and authentication contract when the first remote Client or Runner flow is implemented.
