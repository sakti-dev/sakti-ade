# Blood Host rewrite progress

See [MAP.md](MAP.md) for the inventory of Host capabilities to port.

## Landed in `11809f28`

- Pinned Blood 0.0.23 in the [Nix flake](../../flake.nix). Organized Blood source under `src/`, module tests under the module's `__test__/`, and cross-module tests under `tests/`.
- Proved the Iroh-to-Blood call path over loopback. The [Rust probe](../../apps/host-blood/iroh/src/main.rs) handles streams, and the [Blood dispatcher](../../apps/host-blood/src/transport/iroh.blood) generates replies. Removed the early HTTP and WebSocket prototypes from the Blood Host.
- Ported Project list and register to the [Blood Project domain](../../apps/host-blood/src/projects/). The [parity harness](../../apps/host-blood/tests/projects_parity.py) compares status and body against Rust Host HTTP. It covers invalid paths, linked-worktree deduplication, independent clones, insertion order, and persistence after reopen.
- Verified 26 Blood tests, zero lint findings, the shared library build, the locked Forge build, Iroh smoke, and Project parity. The [Blood Host README](../../apps/host-blood/README.md) records the verification commands.

## Open constraints

- The Iroh Host binds to loopback with relays disabled and announces a fresh endpoint identity at startup. Remote connectivity, application authorization, and rewritten UI integration still need verification.
- Blood can list Projects from a full Rust Host database and register into it. The Blood 0.0.23 SQLite writer rejected the released Host schema because the Worker permission trigger used an UPSERT; the [guarded trigger](SQLITE.md) and the additive Blood Plan tables now ship in one Host migration, so a fresh Host and an upgraded database reach the same schema. The full Mission flow on that migration is still open.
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
submission, transcript and cursor replay after restart, and recovery of an
unfinished turn as interrupted with its partial text. The database is the
Host's own migrated schema. A credentialed provider run is still open.

## Onboarding coordinator

The Blood coordinator supports Prepare, Start, and Message through fake
storage and agent adapters. It preserves the Mission and transcript,
commits agent deltas before exposing them, and checks the current proposal
and attempt before calling the Git review adapter. All 14 focused Blood
tests passed and package check and lint were clean.

The standalone fixture now uses a SQLite Onboarding store and appends
activity to the migrated Host journal in the same transaction as each
transcript change. It saves the exact reviewed draft and approval with
their Mission and attempt IDs before allowing completion.

## Onboarding Git review

The Blood Git adapter captures preflight changes and a bounded diff from a
detached draft worktree. Completion checks the approved proposal and the
current checkout, rejects overlapping changes, and can retry an already
applied review. Focused tests use disposable Git repositories.

The prototype still needs Rust-equivalent protection for setup files and
in-progress Git operations, per-file filter and encoding validation, and
recovery for an interrupted index update. The adapter is enabled only
when the standalone Host is configured with a fixture draft.

## Onboarding Vibe readiness and wire draft

Fake ACP tests cover the private provider working directory, one fresh
session per run, ordered text, and cleanup after refusal or malformed
output. The live readiness smoke test is opt-in and has not been run with
an account. The [Onboarding wire guide](ONBOARDING-WIRE.md) records the
fixture requests and the reference contract.

## Project-to-Onboarding integration

The [end-to-end harness](../../apps/host-blood/tests/projects_parity.py)
uses a separate Iroh client, a migrated SQLite fixture, fake Vibe ACP,
and a detached Git worktree. It exercises idempotent Prepare, Start,
Message, live output, a process kill during the first turn, and transcript
and cursor recovery. It captures a diff, rejects a stale confirmation and
completion without approval, saves explicit approval across a restart,
and applies the reviewed diff. A repeated completion returns the same
commit OID.

Verified with `blood check --all-errors`, `blood lint` (zero findings),
`blood test` (132 passed), and the shared-library build. The standalone
Iroh smoke and parity commands in the [Blood Host README](../../apps/host-blood/README.md)
both passed.

## Next slices

1. Connect Onboarding to the production Mission lifecycle, including its migration, the managed draft worktree, and Code Mode's `onboarding.ready`.
2. Fill out the Onboarding reads, activity history, and remaining actions against the [original stream contract](../architecture/protocol.md#chat-activity-stream).
3. Run the full Rust Mission lifecycle against a database carrying [the adopted trigger guard and Plan tables](SQLITE.md).
