# Profiles and model preferences

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/agents/configuration_contract.blood` | Implement `Profiles.Sqlite(path: str)` with Fs, Clock, Random and Catalog as needed. |
| `apps/host-blood/src/agents/profiles.blood` | Keep `supports_custom_models` and account for Blood's managed adapter ID `vibe` when applying the Rust managed Vibe rule. |
| `.scratch/blood-rewrite/agent-configuration/typed/{port.blood,translation.json}` | `supports_custom_models` was generated and placed in the target module. |
| `apps/host/src/agents/{store,validation,model_preferences}.rs` | Create replay, configuration validation, list ordering, custom-model constraints and revision compare-and-swap. |
| `apps/host/reylo/schema.sql` | Reuse `agents_profiles`, `agents_operations`, and `agent_model_preferences`. |

Own `apps/host-blood/src/agents/profiles.blood` and
`agents/__test__/profile_tests.blood`. Open the migrated database with
the existing delivery SQLite retry pattern. Preserve existing Rust rows.
Profiles return in creation order. Check operation receipts before
validation on replay. Allocate the UUID and insert the successful
operation and profile in the same immediate transaction. A request ID
already used by another agent action conflicts. Validate lengths and
UUIDs without changing configuration payloads. Service calls to Catalog
may use a fake in tests. Preserve model preferences revision, last-writer
compare-and-swap, bounded unique IDs, and order.

Start with an exact replay that returns the same ID after reopen and a
changed replay that conflicts. Follow with stale model settings and a
round trip preserving order. Avoid broad test runs and shared schema edits.

Handoff: include the focused checks and results. Say which generated
starter behavior you kept, what took the most iteration, and which
artifact or example would have helped. If there was no suitable generated
body, describe the first runnable check that got you moving.
