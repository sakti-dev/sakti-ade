# Per-Project integration

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/missions/delivery/contract.blood` | Implement `Integrator.Host` using `IntegrationJob` and `IntegrationReceipt`. |
| `apps/host-blood/src/missions/integration/git.blood` | Reuse private Git plumbing in the same namespace via a thin delivery layer file. |
| `apps/host/src/missions/integration/{git,store}.rs` | Reference for expected tip, reproducible operation, and preserving failed work. |

Own `integration/multi_*.blood` and `integration/__test__/multi_*_tests.blood`.
Validate the claim's identity and resolve checkout through the Project registry.
The first integration expects the frozen base and an absent Mission ref.
Later integrations expect the supplied tip on
`refs/heads/sakti/blood-missions/<build_id>` in that Project's Git object store.
Reject aliased Git stores at admission via the scheduler lane. Reuse a private
index for the patch, a deterministic commit keyed by the exact attempt, and
expected-old CAS. Recovery verifies the exact computed commit when the ref
was already published. A different tip blocks without resetting the registered
checkout or Worker draft. Return typed errors to the coordinator, which owns
durable receipts. First test: integrate two sequential slices in the same Project,
check the second parent, replay, and refuse a moved ref.
