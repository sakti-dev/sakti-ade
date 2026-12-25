# Blood Host rewrite progress

See [MAP.md](MAP.md) for the inventory of Host capabilities to port.

## Landed in `11809f28`

- Pinned Blood 0.0.23 in the [Nix flake](../../flake.nix). Organized Blood source under `src/`, module tests under the module's `__test__/`, and cross-module tests under `tests/`.
- Proved the Iroh-to-Blood call path over loopback. The [Rust probe](../../apps/host-blood/iroh/src/main.rs) handles streams, and the [Blood dispatcher](../../apps/host-blood/src/transport/iroh.blood) generates replies. Removed the early HTTP and WebSocket prototypes from the Blood Host.
- Ported Project list and register to the [Blood Project domain](../../apps/host-blood/src/projects/). The [parity harness](../../apps/host-blood/tests/projects_parity.py) compares status and body against Rust Host HTTP. It covers invalid paths, linked-worktree deduplication, independent clones, insertion order, and persistence after reopen.
- Verified 26 Blood tests, zero lint findings, the shared library build, the locked Forge build, Iroh smoke, and Project parity. The [Blood Host README](../../apps/host-blood/README.md) records the verification commands.

## Open constraints

- The Iroh executable is a local probe with relays disabled. A long-running endpoint, remote connectivity, application authorization, and rewritten UI integration still need verification.
- Blood can list Projects from a full Rust Host database snapshot. The Blood 0.0.23 SQLite writer rejects that snapshot at open, so registration parity uses separate fixtures with the original Project table definition and rows. Production data migration remains open.
- The Rust Host remains runnable as the reference and fallback.

## Next slices

1. Add a long-running Iroh Host entry point. Verify startup, shutdown, and Project requests from a separate client process.
2. Port one conversation subscription and verify event replay after reconnect against the [original stream contract](../architecture/protocol.md#chat-activity-stream).
3. Investigate full-schema SQLite writes on disposable database copies in parallel with the transport work.
