# Packaged cutover and restore

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/tests/packaged_bootstrap.py` | Existing fixture helpers and verification baseline. Parent owns final acceptance run. |
| `apps/host-blood/iroh/src/{bootstrap_db,bootstrap_root}.rs` | Embedded Reylo migrations and exclusive data ownership. |
| `nix/package.nix` and `flake.nix` | Package contract and pinned development environment. |
| `apps/host/tests/host_db_migrations.rs` | Rust-written database fixtures and schema verification. |
| `docs/blood-rewrite/PROGRESS.md` | Current handback gap and prior restore evidence. |

Own packaging and a focused cutover fixture/helper separate from the
parent's E2E. Prepare a disposable Rust-written snapshot containing a
registered repository, approved Specification and active or interrupted
Mission Build with matching Git refs. Use Rust service paths or its
existing fixture builders. Record source release and invariant IDs/OIDs.
Snapshot only after the writer is stopped; preserve consistent SQLite
and owned Git state. Create separate adoption and restore roots before
starting Blood; never mutate the backup. Reuse the package's startup and
data lock. Expose fixture creation and restore as separate steps so the
parent can run one combined test. Verify Rust opens restored data and
can actually operate the same Mission, including a Build read or resume.
Coordinate supported inherited states with the Worker lane. If adoption
needs a bridge, return concrete missing rows or state invariants to the
parent before modifying shared runtime or Reylo. Do not add destructive
restore tooling or run against a user data directory.

## Parent acceptance

The inherited Rust Build Leader state is fenced from dispatch. The
active scenario checks its stable IDs and Git heads, an explicit Blood
resume refusal, and a Rust resume request on a restored copy.

```sh
nix develop -c env PYTHONDONTWRITEBYTECODE=1 python3 \
  apps/host-blood/tests/packaged_bootstrap.py active \
  "$package" target/debug/sakti-host
```
