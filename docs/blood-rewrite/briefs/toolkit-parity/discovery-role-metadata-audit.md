# Discovery metadata audit

Compare the Rust metadata emitted by `apps/host/src/toolkits/codemode/supervisor.rs`
and `declarations.rs` with the actual Blood discovery and inline declaration
paths under `apps/host-blood/src/toolkits/codemode`. Use `discovery_json` and
the existing discovery tests as the reference for how the Blood result is
observed. The Full Access Worker `script.manage` namespace fallback and
binding collision cases already have evidence in `TOOLKIT-PARITY.md`.

Audit two other live roles, using concrete tools granted by both runtimes.
Identify the exact differing JSON field, expected Rust value, and the
smallest focused assertion that would prove parity. Return findings with
file and symbol references. This is a read-only audit. Parent owns runtime
changes, compilation and headless E2E. Follow the shared Python guide.
