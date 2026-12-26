# Blood Host

See the [port map](../../docs/blood-rewrite/MAP.md) for the rewrite scope
and [progress](../../docs/blood-rewrite/PROGRESS.md) for completed work,
verification, and blockers.

## Iroh transport

From the repository root:

```sh
nix develop -c bash -euc '
  cd apps/host-blood
  blood pkg fetch
  blood check
  blood test
  blood lint
  mkdir -p target
  blood build host_blood --emit cdylib --emit-header target/iroh_abi.h -o target/libhost_blood.so
'
nix develop -c env CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 \
  forge build --locked -p sakti-iroh-spike --jobs 2
nix develop -c ./target/debug/sakti-iroh-spike apps/host-blood/target/libhost_blood.so
```

The generated C header and shared library live in this app's `target/`
directory. Forge places the Rust probe in the workspace's `target/debug/`.

The smoke binary opens two loopback Iroh endpoints with relays disabled.
Each bidirectional stream carries one request. Rust caps requests at 64 KiB
and responses at 1 MiB, and calls the Blood export with caller-owned buffers. Blood dispatches
the request and writes the response. The probe checks the health response
and the unknown-request response over the same connection.

### Iroh peer configuration

The standalone Host defaults to loopback. To allow remote peers, set
`SAKTI_BLOOD_IROH_MODE=remote`, `SAKTI_BLOOD_IROH_BIND` to a socket address,
and `SAKTI_BLOOD_IROH_ALLOWLIST` to a comma-separated list of Iroh endpoint
IDs. Optional `SAKTI_BLOOD_IROH_RELAY` selects a configured relay. Use a
concrete reachable address for direct connections. The same allowlist governs
requests and subscriptions. Use a packaged data directory for a persistent Host
identity.

Create or print a probe client's endpoint ID with
`target/debug/sakti-iroh-spike --peer-id /path/to/client-identity-dir`.
Set `SAKTI_BLOOD_IROH_CLIENT_DIR` to that directory when running the probe
with `--connect` or `--subscribe`. If using a relay, set
`SAKTI_BLOOD_IROH_CLIENT_RELAY` to its URL.

For a relay-only Host, use `SAKTI_BLOOD_IROH_MODE=relay-only`. Set the
allowlist and relay URL and leave the bind address unset. Startup reports
`endpoint_id` and `relay_url`. With the probe client identity directory
and relay URL configured, omit the socket argument to `--connect` or
`--subscribe` to dial through the relay.

### Project Clone

Send `POST /v1/projects/clone` with `url` and `destination`. The URL
uses HTTPS or SSH, and the destination is an existing absolute parent
directory. The Host derives the checkout name from the URL and registers
the Project after Git succeeds. The operation returns `destination_exists`
if that checkout path already exists.

If Git finishes but registration fails, register the completed checkout
through `POST /v1/projects` with its path. On a Git failure the Host removes
an empty reservation and keeps non-empty partial output for inspection.

## Running the Host as a separate process

Start the Host from the repository root using a prepared Project database:

```sh
nix develop -c env SAKTI_BLOOD_PROJECT_DB=/absolute/path/to/projects.sqlite3 \
  ./target/debug/sakti-iroh-spike apps/host-blood/target/libhost_blood.so --serve
```

Copy the `endpoint_id` and `address` from its `host_started` JSON line. Run
the client in a separate terminal:

```sh
printf '%s' health | nix develop -c ./target/debug/sakti-iroh-spike \
  --connect "$endpoint_id" "$address"
```

The Host binds to an ephemeral loopback port with a fresh endpoint identity
at each start. It shuts down on SIGINT or SIGTERM. Reuse the same database
path across restarts to retain registered Projects.

## Conversation subscription fixture

Set `SAKTI_BLOOD_CHAT_FIXTURE` on the Host to a private JSON file containing
an array of `plan/captain` activity envelopes with consecutive sequence
numbers starting at 1. Start with `[]` and atomically replace the file to
publish more fixture events. Keep at most 256 events and 64 KiB in the file.

```sh
printf '%s' '{"type":"subscribe","scope":"plan","id":"captain","after_seq":0}' |
  nix develop -c ./target/debug/sakti-iroh-spike \
    --subscribe "$endpoint_id" "$address"
```

The client prints one JSON envelope per line. Reconnect with the last
applied `seq` as `after_seq`. The fixture supports text deltas and resync
for a cursor ahead of the feed. Rust polls the Blood export over a separate
Iroh protocol, preserves per-stream state, and forwards the frames. The Host
currently caps each connection at 60 seconds.

## Project registry over Iroh

The registry accepts a JSON request per stream. List with
`{"method":"GET","path":"/v1/projects"}`, or register with
`{"method":"POST","path":"/v1/projects","body":{"path":"/absolute/checkout"}}`.
The reply has a numeric `status` and a JSON `body` matching the existing
Host Project contract.

## Project-to-Plan integration

The parity script also starts a standalone Host with a fake ACP executable.
It checks Project registration, Plan acceptance, text and terminal events,
duplicate submission, persistent transcript and cursor replay after restart,
and recovery of an unfinished turn as interrupted with its partial text. It
runs plan scenarios on a copy of the Host's own data directory, so the Host
migration supplies the trigger guard and the additive Plan tables. See
[SQLite compatibility](../../docs/blood-rewrite/SQLITE.md).

Standalone Plan is enabled through `SAKTI_BLOOD_PLAN_DB`. Set this and
`SAKTI_BLOOD_PROJECT_DB` to the same prepared fixture for a Project-scoped
run. The provider executable and session directory come from local
`SAKTI_BLOOD_VIBE_BIN` and `SAKTI_BLOOD_VIBE_CWD`. The Host serializes Plan
execution and owns the run independently of the Iroh client connection.
Use a fresh local session directory. Production schema migration, managed
provider configuration, and credentialed runs remain follow-on work.

Set `SAKTI_BLOOD_PROJECT_DB` to an absolute path to an isolated SQLite
fixture with the Host's `projects` table. The parity harness lists Projects
from a full Rust Host snapshot and tests registration on separate fixtures
with the Host's own table definition and rows. The writer opens the full
Host snapshot once the [trigger guard migration](../../docs/blood-rewrite/SQLITE.md)
has run. The Iroh probe binds to loopback
with relays disabled.

Build the pinned Psychoscript helper before running the parity harness:

```sh
nix develop -c bash apps/host-blood/psychoscript-helper/build.sh
```

To compare the original Host against the Blood registry after building the
probe and shared library, run this from the repository root with an absolute
path to a Forge-built Rust Host:

```sh
nix develop -c python3 apps/host-blood/tests/projects_parity.py \
  /absolute/path/to/sakti-host target/debug/sakti-iroh-spike \
  apps/host-blood/target/libhost_blood.so
```

## Onboarding over Iroh

The parity command uses fake Vibe ACP and a copy of the migrated Host
database. The Host makes a detached Git draft under
`SAKTI_BLOOD_DATA_DIR/onboarding-worktrees/<mission_id>` during Prepare.
The harness edits that draft, then fake ACP submits a JavaScript script
through the session-scoped `_sakti/codemode` extension. The disposable
helper at `SAKTI_BLOOD_CODEMODE_HELPER` runs the script and calls back to
the Host for `onboarding.ready`. Iroh carries review, approval, and
completion across restart. The helper build pins Psychoscript v0.21.0
and stages a separate Blood workspace for its native runtime.

The fake ACP extension exercises the Host pipeline. Managed Vibe tool
discovery and the production provider bridge remain separate work.

## Build Worker over Iroh

On a disposable migrated Host database, set `SAKTI_BLOOD_BUILD=1` with the
Plan database and ACP settings above. Set `SAKTI_BLOOD_DATA_DIR` to the Host's
data directory and `SAKTI_BLOOD_CODEMODE_HELPER` to the built Psychoscript
helper. Build approval takes a confirmed Specify revision and a deliverable
ID. The background runner uses the saved Project base to create a Worker
worktree, then stores the diff for integration. Read the result at
`GET /v1/missions/{id}/work-slices` and subscribe to `worker` activity with
the Build ID.

The parity harness uses fake ACP and real Psychoscript for this flow. It
also restarts the Host and checks the saved diff, activity cursor, and
idempotent approval replay.

Set `SAKTI_BLOOD_VERIFY=1` alongside Build to publish the completed Work
Slice to the Host-owned Mission ref and start Verify. Read the pinned commit,
revision, and verdict at `GET /v1/missions/{id}/verify`. The integrated diff
appears at `GET /v1/missions/{id}/projects/{project_id}/diff`. Verify runs an
approved pinned-base script in Bubblewrap against the integrated commit
before the tool-free ACP review. Worktree-sourced verification checks
currently leave Verify blocked.

## Single-Project Merge over Iroh

Set `SAKTI_BLOOD_MERGE=1` with Build and Verify enabled. The Verify
snapshot reports the `review_id`, target branch and reviewed target commit.
Post `{"request_id":"<uuid>","review_id":"<uuid>"}` to
`/v1/missions/{id}/merge` to authorize a fast-forward from that target tip.
Read the queued or terminal receipt with GET on the same route. A successful
merge opens Done. A moved pin sends the Mission back to blocked Verify.
Post to `/v1/missions/{id}/verify/retry` to review the new target. If the
branches diverged, Verify checks a combined candidate and exposes its commit
as `merge_candidate`. Approve the new review ID to deliver that candidate.
A conflict returns `merge_conflict` in the Verify verdict. This path serves
one Project and requires a clean registered target checkout.

## Multi-Project delivery over Iroh

Set `SAKTI_BLOOD_MULTI_PROJECT=1` with the Build, Plan database, data
directory, and provider settings. Submit `{"request_id":"<uuid>","revision":1}`
to the existing Build route to admit the whole approved revision. The
Work Slices route returns the graph's slice states. Subscribe to `worker`
with the Build ID to replay attempt activity. The Verify route returns one
review over the Project candidates, and the Merge route accepts its
`review_id` and reports partial receipts.

Run the separate-process acceptance scenario with the built artifacts:

```sh
nix develop -c env PYTHONDONTWRITEBYTECODE=1 python3 apps/host-blood/tests/multi_delivery.py \
  target/debug/sakti-host target/debug/sakti-iroh-spike \
  apps/host-blood/target/libhost_blood.so
```

The scenario starts with an approved revision in the migrated database. It
uses fake ACP, actual Psychoscript tool calls, and disposable Git repositories.

To exercise creation and approval through the public Iroh routes from a
blank migrated database, run:

```sh
nix develop -c env PYTHONDONTWRITEBYTECODE=1 python3 apps/host-blood/tests/plan_to_delivery.py \
  target/debug/sakti-host target/debug/sakti-iroh-spike \
  apps/host-blood/target/libhost_blood.so
```

The flow submits a scoped Plan turn, posts a Mission proposal to
`/v1/mission-proposals`, then approves it at
`/v1/mission-proposals/{id}/approve`. Specify uses one managed worktree
per Mission member. A revision can carry a pinned-base script that
Verify runs against every Project candidate.

### Mission recovery and controls

With multi-Project delivery enabled, send these requests over the same
Iroh request framing as Build and Merge:

- `POST /v1/missions/{id}/workers/{attempt}/{pause|resume|cancel|retry}`
  accepts a `request_id`. Resume restarts the provider turn in the retained
  worktree with the same attempt ID and a new run generation. Retry assigns
  a new attempt and keeps the previous draft.
- `PUT /v1/missions/{id}/workers/permission-mode` accepts a `request_id` and
  a `permission_mode`. The default is `full_access`. The current Worker
  adapter records an `unsupported_permission_mode` failure for
  `ask_for_approval` or `accept_edits` before launching a provider.
- `POST /v1/missions/{id}/verify/repair` accepts a `request_id`,
  `review_id`, and repair `slices`. Repair adds slices to unfinished
  Projects and schedules a fresh review after integration.

All three return `202` when accepted and `200` on an exact replay. The
`GET /v1/missions/{id}/work-slices` view includes each slice's current
attempt and error code.

Run the recovery scenario against disposable repositories and fake ACP:

```sh
nix develop -c env PYTHONDONTWRITEBYTECODE=1 python3 apps/host-blood/tests/plan_to_delivery.py \
  --recovery target/debug/sakti-host target/debug/sakti-iroh-spike \
  apps/host-blood/target/libhost_blood.so
```

### Mission lifecycle

With multi-Project delivery enabled, `GET /v1/missions/{id}/lifecycle`
returns the current phase, revision, Build and review IDs, blocker, and
whether an interrupted step needs to be resumed. The canonical Build
request uses `request_id` and `revision` for one or more Projects.

- `POST /v1/missions/{id}/resume-all` takes a `request_id` and
  resumes work interrupted by Host shutdown. An explicitly paused or
  cancelled Worker still needs its individual command.
- `POST /v1/missions/{id}/work-slices/adjust` takes `request_id`,
  `build_id`, `retire` (slice IDs), and `add` (deliverables). It
  changes the active graph while retaining the retired attempt records.
- `POST /v1/missions/{id}/turns/cancel` takes `request_id` and the
  `turn_id` returned by Specify. It preserves committed text and discards
  the pending proposal.
- `PUT /v1/missions/{id}/specification` takes `request_id`,
  `expected_revision`, and `proposal`. Approve the saved revision before
  authorizing Build.
- `POST /v1/missions/{id}/turns` with `recovery_build_id` starts an
  advisory conversation against a blocked Build's approved revision. The
  turn receives bounded Build context and has no tool grant.

Exercise the public lifecycle commands and a kill-and-reopen of the Iroh
Host using disposable Git repositories and fake ACP:

```sh
nix develop -c env PYTHONDONTWRITEBYTECODE=1 python3 apps/host-blood/tests/plan_to_delivery.py \
  --lifecycle target/debug/sakti-host target/debug/sakti-iroh-spike \
  apps/host-blood/target/libhost_blood.so
```

### Confined Worker runtime

Multi-Project Build can use a separately configured ACP executable for
`ask_for_approval` and `accept_edits`. The Host operator sets
`SAKTI_BLOOD_RESTRICTED_PROVIDER` to a JSON object with `launcher` (trusted
Bubblewrap executable), `executable`, `arguments`, and `runtime_roots`
(the explicit read-only runtime closure). Use dedicated runtime roots
without Host data or credentials. Restricted dispatch uses the Host
workspace tool bridge. The sandbox has a private session directory and
no worktree mount or network access. The current native Vibe command
continues to support Full Access. Single-Project Build continues to block
restricted modes before provider launch.

A pending tool call returns `approval_required`. During the live Worker
turn, the provider can submit the exact action again after the operator
answers. The Host selects the permission ID and consumes Allow once.
After restart, Resume retains the draft and requires fresh approval.
`GET /v1/missions/{id}/workers/permissions` returns the latest 100 public
permission records across attempts and generations.

Run the confined fake ACP acceptance scenario with Bubblewrap and the
pinned Nix shell:

```sh
nix develop -c env PYTHONDONTWRITEBYTECODE=1 python3 apps/host-blood/tests/plan_to_delivery.py \
  --restricted target/debug/sakti-host target/debug/sakti-iroh-spike \
  apps/host-blood/target/libhost_blood.so
```

## Plan Exploration

A Plan turn with selected Projects creates one Exploration. The Host
saves each Project commit before running the provider. The Plan reply
includes `exploration_id`, and `GET /v1/explorations/{exploration_id}`
reads the saved scope, findings, and status. Evidence tools read tracked
text and search paths in those commits.

To cancel a running turn, send `POST /v1/plan/turns/{turn_request_id}/cancel`
with a fresh `request_id`. An exact replay answers with the same receipt.
Cancellation preserves findings already committed to the transcript.

```sh
nix develop -c env PYTHONDONTWRITEBYTECODE=1 python3 apps/host-blood/tests/plan_exploration.py \
  target/debug/sakti-host target/debug/sakti-iroh-spike \
  apps/host-blood/target/libhost_blood.so
```

## Agent configuration

The Iroh agent settings routes expose the Host catalog, role readiness,
saved profiles, and model and role preferences. Profile configuration is
resolved when new work is accepted. Plan and Specify save their effective
selection on the turn. The canonical Build saves the Worker and Verify
selections with its approved graph, so retry and resume can use the same
model after a settings change or Host restart.

The managed Vibe ACP adapter is the executable provider for this flow.
The agent catalog reports executable readiness without authenticating.
Use the local fake ACP scenario to verify model selection and delivery
without provider credentials:

```sh
nix develop -c env PYTHONDONTWRITEBYTECODE=1 python3 apps/host-blood/tests/plan_to_delivery.py \
  --agent-configuration target/debug/sakti-host target/debug/sakti-iroh-spike \
  apps/host-blood/target/libhost_blood.so
```

## Project and Mission workspace

Project Iroh routes expose `/v1/projects/{id}/files`, `/git`, and
`/scripts`. File previews accept an encoded `?path=`. Mission file and
diff routes take a Project ID and can read the integrated commit even
when there is no live Mission worktree.

Script actions resolve the script ID against the Project or Mission
manifest and use the Host's package manager. Launch requires a live
workspace. Status reads persist the latest observed output in SQLite.
On a graceful Host shutdown, the native supervisor stops its managed
children. Startup marks previously running records interrupted.

```sh
nix develop -c env PYTHONDONTWRITEBYTECODE=1 python3 apps/host-blood/tests/workspace_parity.py \
  target/debug/sakti-host target/debug/sakti-iroh-spike \
  apps/host-blood/target/libhost_blood.so
```

## Packaged local Host

`nix build .#sakti-host-blood` builds the launcher, Iroh probe, Blood
library, and Psychoscript helper. Start it with an explicit data directory:

```sh
./result/bin/sakti-host-blood --data-dir /absolute/path/to/host-data
```

The Host takes `host.lock` before opening `host.sqlite3` and runs the
same embedded Reylo migrations as the Rust Host. Start with an empty
directory or a backup of a supported Rust Host data directory. Stop the
Rust Host before using its data directory directly. Keep the backup for
rollback across schema upgrades. Restore that backup to return to Rust
after Blood has run Missions. The two runtimes keep distinct Mission
execution state.

Read the `host_started` JSON line from stdout. The persisted local
endpoint ID survives restart. The client gets the current loopback address
from each startup and resumes its Iroh subscription from its saved cursor.
Other devices and relays are outside this local mode. For provider-backed
turns, supply the existing ACP executable and working-directory settings
(`SAKTI_BLOOD_VIBE_BIN`, `SAKTI_BLOOD_VIBE_CWD`).

Run the packaged acceptance test with a built Rust Host as the snapshot
producer and rollback reader:

```sh
nix develop -c env PYTHONDONTWRITEBYTECODE=1 python3 \
  apps/host-blood/tests/packaged_bootstrap.py ./result target/debug/sakti-host
```

For an inherited active Build, add `active` before the package path.
This scenario uses fake ACP and a disposable Rust snapshot. It exercises
Resume All, a restart during Worker approval, Verify and Merge, Git
replay, and restoring the saved snapshot in Rust.
