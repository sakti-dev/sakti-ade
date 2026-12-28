---
name: blood-rewrite-e2e
description: Run and diagnose end-to-end tests for Sakti's Blood Host rewrite over Iroh. Use for parity, cross-module Host integration, fake ACP and Psychoscript flows, or restart and cursor replay checks in apps/host-blood.
---

# Blood Host end-to-end verification

Run from the repository root in the pinned Nix shell. Follow
[AGENTS.md](../../../AGENTS.md) for Forge, build limits, and test layout.
Use the [Host README](../../../apps/host-blood/README.md) for the executable
commands and the [parity harness](../../../apps/host-blood/tests/projects_parity.py)
for the current scenarios.

## Verification ownership

The integration owner personally writes or updates tests and fixtures,
including fake ACP scripts, and runs all builds, focused checks, parity,
and headless E2E. Keep worker assignments implementation-only. Use
disposable data on one machine for acceptance. Give private helpers
and constants file-specific names when sibling Blood tests share a
namespace.

## Rebuild the artifact that changed

Check for active test or build processes in the checkout first. Reuse
artifacts already built from the relevant inputs.

| Change being verified | What to run or rebuild |
| --- | --- |
| Python harness only | Rerun the harness with the same binaries. |
| Blood Host source or package inputs | Run a focused Blood test, then build `apps/host-blood/target/libhost_blood.so` and its generated header. |
| Iroh probe or Rust-side ABI | Build `sakti-iroh-spike` with Forge and run Iroh smoke before parity. Rebuild the library too if the ABI changed. |
| Reylo schema or Rust Host behavior used by the harness | Run the relevant Forge test and `nix develop -c build-host`. After migration changes, rebuild the Iroh probe with Forge too. Both binaries embed Reylo migrations and need to agree before cutover. |
| Psychoscript helper source, copied Code Mode inputs, or upstream pin | Run `nix develop -c bash apps/host-blood/psychoscript-helper/build.sh`. The harness resolves the helper next to the Blood shared library. |

For a local iteration on Blood transport or domain behavior, the build
command in the README can take `--opt 0 --lto off`. Use the requested
release configuration for release verification. Time the build and the
harness separately when investigating a slow run.

For a new native callback, smoke-test registration and buffer framing in
isolation before the full Host build. Use a bounded dynamic buffer for
large JSON responses in Blood. A large fixed array literal can make
native code generation dominate the run.

Reuse the checkout or the same disposable package path across rebuilds.
Copy the Psychoscript helper as a regular file into a disposable package,
or place its symlink there after Blood checks and builds. Remove that
symlink before rebuilding at the same path.
Give each Host run fresh data and Git checkouts inside its fixture. In
Blood 0.0.23, compare `du -sh ~/.cache/blood/v1/ws ~/.cache/blood/objs`
with `blood cache prune --max-gb 3 --dry-run` when diagnosing space
growth. The prune budget did not cover workspace objects or test
bundles in the observed cache. Build snapshots at new paths can leave
additional workspace cache buckets.

On Blood 0.0.25, an isolated Host and helper build/test run used 1.2 GiB,
including 916 MiB of workspace cache. With a 1 GiB budget the prune dry
run reported 254.5 MiB reclaimable and 22.1 MiB unmanaged. Measure actual
cache growth separately when testing repeated builds or old buckets.

## Drive the public flow

```sh
nix develop -c python3 apps/host-blood/tests/projects_parity.py \
  target/debug/sakti-host target/debug/sakti-iroh-spike \
  apps/host-blood/target/libhost_blood.so
```

The harness launches a Rust HTTP reference Host and a standalone Blood
Host with separate Iroh clients over loopback. It creates disposable
databases and Git checkouts. Reuse its fixtures and fake ACP peers.
Exercise real Psychoscript when checking JavaScript execution or tool
dispatch. Use the managed-worktree scenarios when asserting that Host or
agent code makes the edits. Keep credentials and personal Host data out
of the run.

For restart coverage, reopen the same disposable database with a fresh
Host process and use the new endpoint from `host_started`. Resume from the
last applied `seq` using `after_seq`. Assert durable state and an observable
effect when testing retries, such as a stable commit OID, one approval
receipt, or one accepted turn. For failure paths that publish a review,
assert the failed or interrupted turn leaves no review available.

For Worker resume, drive the public command and let the background scheduler
claim the work with its usual fresh candidate ID. Check the returned attempt
ID and read an edit from the original worktree in the resumed provider turn.
In scheduler tests, also submit an outcome from the earlier run generation
after resuming and assert that it cannot publish.

For Iroh network isolation on one machine with Docker, run
`nix develop -c python3 -B apps/host-blood/tests/iroh_docker.py` with the
probe, Blood library and Forge-built `relay_fixture` example paths. The
direct case uses separate containers on one internal network. The HTTPS
case gives Host and client separate internal networks joined by the relay,
with the test CA and relay-only mode on both peers. Record the result as
single-machine transport acceptance, including the isolation topology and
certificate verification used by the fixture.

For permission continuation, keep ACP request IDs unique across the entire
provider session, including repeated calls with identical tool arguments.
The Host binds consent to the action and run generation, while the ACP
bridge tracks the transport request IDs independently.
Classify fake ACP prompts by their role before checking `saktiTools`
metadata. A Verify turn with pinned CodeDB has the same transport metadata
as a Worker or Specify turn. Exercise the expected tool on that turn and
assert a marker in the outer Iroh harness so a tool-free fallback cannot
silently satisfy the test.
An Onboarding review snapshots the draft through a temporary Git index.
For a file edited directly in the draft, assert its patch in the live
workspace's `unstaged.entries` and verify the actual staged entries stay
empty. Check the reviewed proposal through the Onboarding route.

## Isolate a failure before rebuilding

- **Startup or missing tables** — check the startup output and the
  Rust baseline's migration version. Confirm the test copied the
  migrated database and passed its absolute path.
- **Store failures on an approved write** — compare the statements and
  stored values against the migrated schema's checks and triggers.
  A small lane fixture can accept values the real Host schema rejects.
- **Iroh or FFI** — run the probe's health and unknown-request smoke.
  For manual requests, use the current endpoint ID and address from a
  standalone Host. See the README's separate-process example.
- **Reads pass and writes return `invalid_request`** — compare a failing
  request's full Iroh envelope with the input to the focused wire test.
  The dispatcher receives `method`, `path`, and a nested `body`.
  Test that framing as well as the domain body.
- **Transient `stream_unavailable`** — reconnect from the last event
  sequence you consumed, with a bounded retry. Keep assertions for
  strictly increasing sequences and the expected terminal event.
- **ACP or helper** — check the provider reply ID, session, turn grant,
  and helper path. Distinguish provider exit, script refusal, and Host
  timeout. Include fake-provider stderr or its exception log when a
  terminal phase records only `harness_failed`. Inspect this before
  changing the production dispatcher or rebuilding the library.
  If the fake provider received no prompt, compare the saved ACP input
  and its encoded byte length with the adapter's pre-launch limits.
  For managed scripts, use the pinned Nix executable and verify worktree
  effects and durable status. A fixture executable outside the sandbox
  is not available to the child.
  When a script runs multiple Bash calls, inspect the shared
  script deadline and the enclosing turn before changing the outer E2E
  wait. A timeout test should assert the child was reaped.
  The Plan-to-Delivery toolkit fixture waits for several Worker scripts,
  a dependent slice, Integration and Verify. Allow for that whole
  sequence in the fixture and keep the Host's individual deadlines.
- **Replay or approval** — compare the persisted turn or revision with
  the response and subscription cursor. Check that retries preserve the
  original identity and do not repeat side effects.
- **Lifecycle gate** — rerun the scenario with a retained disposable
  directory and read the delivery gate, authorization, and effective
  slice rows together. An older Blood Build may have a persisted graph
  and a `preparing` authorization. Confirm whether the failing step read
  that state or hit a transient SQLite error during background dispatch.
- **Cloning a WAL fixture** — after stopping the source Host, use SQLite's
  backup API when forking a scenario into parallel recovery cases. Let
  each process open its own WAL and shared-memory files.

Report the exact commands and results, which artifacts were rebuilt or
reused, and which scenarios ran through separate processes. Consult
[PROGRESS.md](../../../docs/blood-rewrite/PROGRESS.md) for outstanding
production gaps and update it when a slice or verification status changes.

## Refine after a run

Before handing back an E2E run, review user feedback and the actual test
output. If they reveal a correction useful for future runs, update the
relevant step in this skill. Examples include an artifact that genuinely
needed rebuilding, a misleading diagnostic, or a quicker check that
isolated a failure. Record run-specific results in the progress log.
Keep the skill as-is when the guidance already fits. Recheck changed
commands and links before reporting the update.
