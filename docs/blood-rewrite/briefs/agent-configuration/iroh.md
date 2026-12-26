# Iroh catalog and settings wiring

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/agents/configuration_contract.blood` | The `Catalog`, `Profiles`, `Preferences` seams and public DTOs. |
| `apps/host-blood/src/transport/agents_runtime.blood` | Keep the in-place route matcher. Add public `agent_config_wire(method: str, path: str, text: str) -> Option<str>` with the three service effects. |
| `apps/host-blood/src/transport/iroh.blood` | Reuse the namespace's `iroh_reply` and `iroh_error`. The parent installs the live route hook. |
| `apps/host/src/agents/http.rs`, `crates/protocol/src/agent.rs` | Reference routes, JSON/status conventions and valid methods. |

Own `apps/host-blood/src/transport/agents_runtime.blood` and
`transport/__test__/agent_config_wire_tests.blood`. Reuse existing
Iroh `body` envelopes. Implement GET catalog and role capabilities,
GET/POST profiles, GET/PUT preferences, POST selections, and GET/PUT
model preferences for one agent. Distinguish omitted role updates
(preserve), JSON null (clear), and an object (set); translate to
`RoleSelectionUpdate` before calling the service. Check Blood derived
`Option` behavior in a probe. Use a small boundary decoder if nested
options collapse. Map errors using the Rust HTTP mapping. Return None
for unrelated routes. No live SQLite/providers in this lane.

There was no useful translated body for HTTP/JSON routing. The starter
contains a route matcher in the target file. First use fake services
to prove successful GET, invalid method and malformed body, then cover
all three role-update states and profile replay response status.
The parent owns Plan, Specify, Build and Verify admission/dispatch
wiring and combined E2E. Report the exact remaining hook after finishing.

Handoff: include the focused checks and results. Say which generated
starter behavior you kept, what took the most iteration, and which
artifact or example would have helped. If there was no suitable generated
body, describe the first runnable check that got you moving.
