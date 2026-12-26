# Host data directory ownership

| Artifact | What to use |
| --- | --- |
| [Shared interface](README.md) | Storage filenames, startup order and CLI contract. |
| `apps/host/src/plan/mod.rs` | Rust Host directory ownership and private file behavior. |
| `apps/host-blood/iroh/src/main.rs::standalone` | Existing shutdown and probe-only Plan lock. Parent will wire your module. |

Own `apps/host-blood/iroh/src/bootstrap_root.rs` and colocated Rust tests.
Expose `pub(crate) struct DataRoot` with `acquire(path: &Path) ->
anyhow::Result<Self>`, `path(&self) -> &Path`, and `database(&self) ->
&Path`. Hold the acquired lock file in the guard for its lifetime.
Use the Rust Host-compatible `host.lock`, private directory/file
permissions, and protections around symlink and nonregular targets.
Accept a fresh directory and existing Rust directory. Fail predictably
when another Rust or Blood Host holds it. Avoid writing into a live DB
during acquisition. Test create/acquire, contention, reopen and unsafe
paths before integration. Leave CLI parsing, env configuration and
shutdown wiring to the coordinator. Use a private test harness or
coordinate temporarily loading your module without editing main.rs.
Filesystem and OS locking remain Rust using standard APIs.
