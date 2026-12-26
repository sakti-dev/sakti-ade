# Bootstrap and upgrade the shared SQLite database

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/bootstrap/admission.blood` | Translated admission rule for four metadata/population combinations. |
| `.scratch/blood-rewrite/host-bootstrap/typed/translation.json` | Typed translation details. |
| `apps/host/src/db/migrate.rs` and `apps/host/reylo/` | Canonical Reylo history, checksum and schema rules. |
| `apps/host/tests/host_db_migrations.rs` | Existing migration expectations. |

Own `apps/host-blood/iroh/src/bootstrap_db.rs`, its tests, and Rust
migration dependencies if needed. Expose `pub(crate) async fn
prepare_database(path: &std::path::Path) -> anyhow::Result<()>`. The
caller already holds the canonical data lock. Reuse the same pinned
Reylo migrator and checked-in SQL through an explicit path or shared
library. Avoid duplicating SQL/history, running the Rust Host binary,
or stamping metadata by hand. Verify current schema, preserve WAL and
busy policy, refuse unmanaged or future/incompatible schema, and preserve
data when upgrading a supported snapshot. Test fresh, reopen, legacy
managed upgrade with sample data, and unmanaged rejection without new
writes. Verify any Cargo.lock edits. Keep Cargo builds/tests through Forge.
The translated rule is parity evidence for the preflight condition.
