# Specify contract fixtures

Durable conversation, follow-up requests, immutable specification and stale-revision responses.

- `approve-spec.json`
- `cancel.json`
- `conversation.json`
- `save-spec.json`
- `spec-empty.json`
- `specification.json`
- `stale-spec.json`
- `submit.json`
- `turn-cancelled.json`
- `turn-completed.json`
- `turn-failed.json`
- `turn-interrupted.json`

These are shared read-only inputs for independent implementations. Rust round-trip
checks live in crates/protocol/tests/specify_build_wire.rs. Semantic validation
remains the responsibility of each service and Client decoder; valid JSON/Serde
alone does not establish authority, scope, lifecycle consistency or bounds.

Exact routes, errors, replay and race rules: docs/architecture/specify-build-adapters.md.
