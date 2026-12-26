# Preferences and selection resolution

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/agents/configuration_contract.blood` | Implement `Preferences.Sqlite(path: str)` and `Selections.Live`. Layer requirements may include Catalog, Profiles and Preferences. |
| `apps/host-blood/src/agents/preferences.blood` | Keep the typed `selection_source` rule and apply it to actual `Selection` values. |
| `.scratch/blood-rewrite/agent-configuration/typed/{port.blood,translation.json}` | `selection_source` was generated. It projects presence only, so policy failures must be handled separately. |
| `apps/host/src/agents/{store,validation,mod}.rs` | Reference revisioned writes, role preference lookup, explicit ranking and profile matching. |
| `apps/host/reylo/schema.sql` | Reuse `agents_preferences`, `agents_ranking`, `agents_operations`, `agent_role_preferences` and `agents_disabled`. |

Own `apps/host-blood/src/agents/preferences.blood` and
`agents/__test__/preference_tests.blood`. Use the existing shared
SQLite schema and transaction pattern. Existing Rust selections
expressed as JSON must still decode. On updates distinguish preserving,
clearing, and setting Plan and Verify overrides. Permit the empty fresh
state, bump revision in the transaction, and deduplicate manual selections
with the operation journal before incrementing ranking. Keep a saturated
counter and deterministic output. Reuse Catalog and Profiles services
where relevant. Never overwrite a selected configuration using whatever
a profile happens to contain later.

For new work resolve explicit choice first, then the Plan or Verify
override, then global default, then the supplied managed fallback.
Specify and Worker share the global default. Validate selected runtime
enablement, exact profile/configuration equality, and execution catalog
support after choosing. Unavailable selected candidates surface a typed
error. Rankings never select a provider. First test role precedence and
profile mismatch using fakes, then update/replay, old revisions, and
explicit-selection deduplication using a migrated-schema fixture.

Handoff: include the focused checks and results. Say which generated
starter behavior you kept, what took the most iteration, and which
artifact or example would have helped. If there was no suitable generated
body, describe the first runnable check that got you moving.
