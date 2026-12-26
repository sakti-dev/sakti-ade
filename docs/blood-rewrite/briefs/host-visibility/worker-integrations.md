# Worker integration receipts

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/transport/worker_integrations_wire.blood` | Implement `worker_integrations_route` for the snapshot only. |
| `apps/host/src/missions/integration/{http,store}.rs` | Use `snapshot`, `Entry` and the current selection query to match attempt keys, state and receipts. |
| `apps/host-blood/src/missions/integration/{results,multi_integrator}.blood` | Reuse legacy/current persisted state and commit values. Own a new `inventory.blood`. |

Start with `{"method":"GET","path":"/v1/missions/11111111-1111-4111-8111-111111111111/worker-integrations"}`.
Assert a known Mission without work gives an empty array. Cover
pending and integrated attempts and a recorded failure. Expose the
exact persisted commit receipt where available. Read historical
Rust-written and current Blood-managed state. Check Mission ownership,
deterministic slice order and malformed UUIDs. Keep retry commands
outside this read lane. Translation candidate inspection found SQL,
receipt projection and no standalone helper to extract.
