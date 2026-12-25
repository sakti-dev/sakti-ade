# Blood Host rewrite progress

See [MAP.md](MAP.md) for the inventory of Host capabilities to port.

## Landed in `11809f28`

- Pinned Blood 0.0.23 in the [Nix flake](../../flake.nix). Organized Blood source under `src/`, module tests under the module's `__test__/`, and cross-module tests under `tests/`.
- Proved the Iroh-to-Blood call path over loopback. The [Rust probe](../../apps/host-blood/iroh/src/main.rs) handles streams, and the [Blood dispatcher](../../apps/host-blood/src/transport/iroh.blood) generates replies. Removed the early HTTP and WebSocket prototypes from the Blood Host.
- Ported Project list and register to the [Blood Project domain](../../apps/host-blood/src/projects/). The [parity harness](../../apps/host-blood/tests/projects_parity.py) compares status and body against Rust Host HTTP. It covers invalid paths, linked-worktree deduplication, independent clones, insertion order, and persistence after reopen.
- Verified 26 Blood tests, zero lint findings, the shared library build, the locked Forge build, Iroh smoke, and Project parity. The [Blood Host README](../../apps/host-blood/README.md) records the verification commands.

## Open constraints

- The Iroh Host binds to loopback with relays disabled and announces a fresh endpoint identity at startup. Remote connectivity, application authorization, and rewritten UI integration still need verification.
- Blood can list Projects from a full Rust Host database snapshot. The Blood 0.0.23 SQLite writer rejects the snapshot because of an UPSERT in the Worker permission trigger. A trigger guard let Project registration pass on disposable copies in both WAL and DELETE modes. The production schema is unchanged. See the [reproduction and migration checks](SQLITE.md).
- The Rust Host remains runnable as the reference and fallback.

## Standalone Iroh Host

- The [Iroh executable](../../apps/host-blood/iroh/src/main.rs) can run as a persistent Host process. It reports the endpoint address and shuts down on SIGINT or SIGTERM. A separate CLI process sends requests over Iroh while Blood handles the response.
- The [parity harness](../../apps/host-blood/tests/projects_parity.py) now checks health, Project registration, SIGTERM, and reopening the same database after restarting the Host.

## Conversation subscription fixture

- A separate Iroh client subscribes to `plan/captain` using the existing `after_seq` cursor shape. Blood turns an atomically replaced fixture into activity envelopes. Rust carries newline-delimited frames over a dedicated Iroh protocol.
- The end-to-end harness passed live delivery, health during an open subscription, reconnect and ordered replay without duplicates, and resync for a future cursor. The feed is fixture-backed and currently supports text deltas for one conversation.

## Project-to-Plan integration

The Project → Plan → agent integration runs over Iroh against a disposable
Host database and fake Vibe ACP process. The end-to-end harness verifies
Project-scoped acceptance, committed text and terminal events, duplicate
submission, and transcript and cursor replay after restart. Production
schema migration and a credentialed provider run are still open.

## Next slices

1. Back the Iroh conversation subscription with a durable activity journal and validate receipt order, replay gaps, and Host restart against the [original stream contract](../architecture/protocol.md#chat-activity-stream).
2. Verify the SQLite trigger replacement against both engines before choosing a production migration.
