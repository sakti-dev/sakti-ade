# Build contract fixtures

Pinned specification/base approval, recoverable per-Project ledger and partial failure.

- `approve.json`
- `base-changed.json`
- `partial-failure.json`
- `preparing.json`
- `preview.json`
- `ready.json`
- `retry.json`

These are shared read-only inputs for independent implementations. Rust round-trip
checks live in crates/protocol/tests/specify_build_wire.rs. Semantic validation
remains the responsibility of each service and Client decoder; valid JSON/Serde
alone does not establish authority, scope, lifecycle consistency or bounds.

Exact routes, errors, replay and race rules: docs/architecture/specify-build-adapters.md.
