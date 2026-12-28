# Live Leader discovery declarations

Start with the new `orchestration.status` declaration in
`apps/host-blood/src/toolkits/codemode/leader_documents.blood`. Compare the
Rust `description` and `docs` in `apps/host/src/missions/specify/bindings.rs`.
Port the missing declarations for `orchestration.status`, `worker.message`,
and `work_slice.manage`. Match schema fields and namespace for the real
granted calls. Do not add tools to any role or change valid inputs.

Own the declaration file and adjacent focused tests. Show that an active
Leader discovers the three declarations and that an absent grant filters
them out. Leave role-specific subagent metadata and the Python fixture to
integration. The metadata starter is a direct port. Parent compiles and
runs E2E. Follow the shared worker guide for Python.
