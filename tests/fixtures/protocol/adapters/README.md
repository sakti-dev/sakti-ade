# Adapters contract fixtures

Pinned installation identities, failed updates, auth and no-tools policy preflight outcomes.

- `auth-required.json`
- `failed-update.json`
- `install.json`
- `installing.json`
- `not-installed.json`
- `policy-unsupported.json`

These are shared read-only inputs for independent implementations. Rust round-trip
checks live in crates/protocol/tests/specify_build_wire.rs. Semantic validation
remains the responsibility of each service and Client decoder; valid JSON/Serde
alone does not establish authority, scope, lifecycle consistency or bounds.

Exact routes, errors, replay and race rules: docs/architecture/specify-build-adapters.md.
