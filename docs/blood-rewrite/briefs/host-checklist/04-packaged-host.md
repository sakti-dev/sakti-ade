# MAP 4. Packaged Host and headless cutover

Own the remaining production implementation for this entire checkbox.
Read MAP, PROGRESS including past active Build cutover and Rust restore
passes, and the shared worker guide. Start from the live implementation
in `nix/package.nix` (`saktiHostBlood`), `flake.nix`, and
`apps/host-blood/iroh/src/bootstrap_root.rs` and `bootstrap_db.rs`.
Follow the public entry point of the packaged launcher to the existing
startup, logging, shutdown, and migration paths.

Compare the Rust Host default data and logs, environment overrides,
startup/shutdown diagnostics, restart behavior, SQLite/Git ownership and
supported snapshot/restore/cutover behavior. Repair concrete production
gaps and report any verified historical behaviors still present, with
the exact route or launcher path. Preserve runtime paths and defaults
already covered. Compare the supported active-Build cutover with the
recovery worker's contract through the parent before proposing a shared
change. Use disposable input only and keep actual user data untouched.
Existing direct and HTTPS relay evidence is single machine and sufficient.

Parent acceptance uses the existing `apps/host-blood/tests/packaged_bootstrap.py`
and `cutover_fixture.py`, fresh and inherited data, package restart, and
the existing local Iroh scenarios. The parent owns all tests, fixture
edits, builds, checks, parity and E2E, including Forge for Rust. Own
package and standalone bootstrap production paths only. No UI, native
provider, or recovery scheduler changes. Report any shared fallback or
invariant the parent needs to fix. Translation does not apply to Nix or
native bootstrap packaging.
