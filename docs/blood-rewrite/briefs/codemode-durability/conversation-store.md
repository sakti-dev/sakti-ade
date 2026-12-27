# Scoped durable store

| Artifact | Work |
| --- | --- |
| `apps/host-blood/src/toolkits/codemode/conversation_store.blood` | Keep the snapshot, upsert and byte-count SQL starters. Add load and all-or-nothing set/delete operations. |
| `apps/host-blood/src/toolkits/codemode/contract.blood` | Use `StoreEntry`, `StoreDelta`, and the 256 KiB value and 1 MiB conversation budgets. `value_json` is JSON text, never executable source. |
| `apps/host/src/toolkits/codemode/store/mod.rs` | Match scope isolation, savepoint rollback, update ordering and byte accounting. |

Implement `load_conversation_store(path, scope, conversation_id) -> Vec<StoreEntry>`
and `apply_conversation_store_delta(mut db, scope, conversation_id, delta, updated_ms) -> u64`
with `DurabilityError`. `scope` is `OverflowScope`; the second API
participates in the parent's run settlement transaction. Reject malformed
JSON and out-of-budget writes without leaving a partial delta. Follow the
Rust set/delete semantics, including replacing existing values, and verify
using a disposable migrated table with existing Rust-shaped rows. Parent
owns runtime integration and E2E. The SQL and transactional boundary is
hand-written.
