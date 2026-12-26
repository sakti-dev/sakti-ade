# Worker capability and configured model inventory

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/transport/worker_capabilities_wire.blood` | Implement `worker_capabilities_route` for the inventory and Pi models endpoints. |
| `apps/host-blood/src/workers/{restricted_capability,restricted_launch}.blood` | Use the existing runtime admission rules and safe preparation seams. Report only modes that the running Host implements. Own a new `capabilities.blood`. |
| `apps/host-blood/src/agents/{catalog,preferences}.blood` | Reuse existing discovery and configuration, where applicable. |
| `apps/host/src/workers/execution/{capabilities,production}.rs`, `apps/host/src/harnesses/providers/pi/config.rs` | Rust wire DTO, readiness/blocker rules and Pi configured model projection. |

First wire test sends `{"method":"GET","path":"/v1/worker-runtime-capabilities"}`.
Use an injected available and unavailable provider to exercise envelope,
ordering and readiness. Also expose
`GET /v1/worker-runtime-capabilities/pi/models`. Use a disposable Pi
configuration. Model inventory must expose model metadata only. Check
that provider secrets and local paths cannot appear in the reply. A
GET must neither launch a provider session nor install software. Keep
adapter implementation, authentication, installation and credentials
outside this read lane. Translation inspection found that the useful
restricted-mode rule is already translated in the target. Remaining
work combines configuration IO, existing policies and wire projection.
