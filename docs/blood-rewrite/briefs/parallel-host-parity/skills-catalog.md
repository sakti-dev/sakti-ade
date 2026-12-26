# Skills catalog API

Read `AGENTS.md` and the shared briefs guidance. Own `skills/catalog.blood`, a
dedicated catalog wire module, and their focused tests. Parent owns the shared
Iroh dispatch hook and acceptance. Work against disposable services only.

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/skills/catalog.blood` | Start at `catalog_request`. Keep the Rust pagination and search constraints and map the typed target to a fixed upstream route. |
| `apps/host/src/skills/catalog.rs` | Reference for list, sources, source detail, bounded JSON, rate limits, token enrollment and secret storage. |
| `apps/host-blood/src/transport/mission_inventory_wire.blood` | Existing Iroh query parsing and percent decoding. Reuse compatible helpers. |
| `apps/host-blood/src/transport/skills_wire.blood` | Existing skill wire conventions and JSON reply helpers. |

Implement a service seam for catalog requests and an Iroh handler for `GET`
on `/v1/skills/catalog`, `/v1/skills/catalog/sources` and the owner/repo
detail route. Envelope example `{"method":"GET","path":"/v1/skills/catalog?page=0&q=testing"}`.
Validate before I/O, pass through valid bounded JSON on success, and match
Rust's unavailable and rate-limited status and response. Test the handler
using an injected catalog. Carry the production enrollment, retry and secret
store behavior into the backend contract, use established TLS tooling, and
report which wiring stays with the parent. Keep origin, headers and credential
handling internal. Do not make external requests during tests. The request
policy was adapted manually because the Rust logic is embedded in async
Axum and reqwest handlers. Coordinate compile and test runs with the parent.
