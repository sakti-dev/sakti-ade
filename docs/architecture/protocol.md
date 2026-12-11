# Client–Host protocol

The scaffold performs a single versioned health check. The Rust wire types and constants live in `crates/protocol`. The TSX Client validates the JSON response in `apps/client/src/host-connection.ts`. Update both sides and their contract tests together when the wire format changes.

| Item | Contract |
| --- | --- |
| Endpoint | `GET http://127.0.0.1:47735/v1/health` |
| Success | HTTP 200, `Content-Type: application/json` |
| Body | `{"protocol_version":1,"status":"ok"}` |
| Unknown path | HTTP 404 |
| Startup diagnostic | Invalid address and bind failure exit nonzero |

Host listens on `127.0.0.1:47735` by default. `SAKTI_HOST_ADDR` overrides it with a numeric loopback socket address, including an IPv6 loopback address. Port `0` lets the OS select a port. A successful bind produces a JSON log record on stderr with `.fields.event` set to `host_started` and `.fields.address` set to the effective address. The Client probes the fixed default endpoint.

The Client shows **Host connected** on a valid HTTP 200 response for protocol version 1. A transport error or non-200 response shows **Host unavailable**. An invalid or unrecognized payload shows **Invalid Host response**. A valid payload with a different protocol version shows **Incompatible Host version**. **Check again** repeats the probe.

## Reconnect direction

The live product protocol will deliver state updates and let a reconnecting Client recover from durable Host state. It must support reopening a conversation after the Client disconnects and reading the latest Mission state while work continues on the Host. Establish the reconnect and authentication contract when the first remote Client or Runner flow is implemented.
