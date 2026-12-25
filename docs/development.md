# Development

## Development environment

The default flake shell provides Cargo, Rust, the pinned Forge wrapper, and the shared libraries for the upstream NSH 0.10.0 Linux host. On NixOS, the prebuilt host uses `nix-ld` with the libraries provided by this shell. Use a Wayland or X11 graphical session to open the native Client.

```sh
nix develop
rustc --version
forge --forge-version
forge doctor
```

For automatic activation, install direnv on the host and enable its shell hook once. In Zsh, place `eval "$(direnv hook zsh)"` in `~/.zshrc`. Review and approve `.envrc` with `direnv allow .` in each trusted worktree. With nix-direnv installed, the shell environment is cached under that worktree's `.direnv/`. [direnv setup](https://direnv.net/docs/hook.html) · [nix-direnv setup](https://github.com/nix-community/nix-direnv)

For one unattended command, use `nix develop -c` from the workspace root.

```sh
nix develop -c build-host
```

The default shell blocks direct Cargo builds and tests and sets `CARGO` to a Forge wrapper for NSH's generated Rust runners. Use `nix develop -c test-host <filter>` for focused Host tests, `nix develop -c build-host` to build the Host, and `nix develop -c fmt-check` to check Rust formatting. The Host build and test commands cap compilation at two jobs. The `.#cargo` shell provides the plain toolchain for the documented Clippy command.

Without Nix, install Rust at or above the version specified in [Cargo.toml](../Cargo.toml) and a C toolchain for the Host. Install `curl` and `jq` for the Host smoke script. On Linux, the upstream NSH 0.10.0 host needs GTK 4.14 or later and WebKitGTK 6.0 runtime libraries. [Native Shell installation](https://nsh.dev/docs/installation/#linux)

### Approved Independent Verify check

For a single-Project Mission, set `content.verification_check` to `{"script":"scripts/verify.sh"}` when saving a specification through `PUT /v1/missions/{id}/specification`, then approve that revision. The shell script must already be committed at the Project's frozen Build base. The Host runs it against the exact reviewed candidate on Linux using Bubblewrap from the dev shell. The check has a writable temporary checkout, a 60-second deadline, and access to the read-only Nix store. Use dependencies already available in the Nix environment.

A successful check supplies the reviewer with a receipt. Exit codes 1–125 report candidate failures. The Host records a finding and wakes the Leader to propose repair Work Slices. After integration, the Host runs the same approved check against the new candidate. The Verify endpoint includes `check_receipt` with the script's source commit, checked commit, and exit status. Failed checks can include a short excerpt of safe output. An unavailable sandbox, missing script, shell execution error, or timeout leaves Verify retryable.

The Leader receives previous repair objectives when the same approved script revision returns the same exit status on a new candidate. Repeating only objectives already tried pauses the Mission with `verify_no_progress`. The automatic repair window permits up to three rounds, then pauses with `verify_budget`. An operator can supply new direction to open another repair window.

If an automatic Pi Worker in Full Access times out after committing, **Resume All** can reopen its saved session on the same Work Slice. Host requires proof that the original process stopped and that the Worker worktree is clean at the recorded commit. The resumed turn confirms that commit before Host publishes it for integration. A missing session or a changed worktree leaves the attempt blocked for inspection.

## Host schema and typed queries

Edit `apps/host/reylo/schema.sql` for schema changes. From `apps/host`, use a disposable SQLite file and commit the generated migration and updated lock.

```sh
reylo migrate deploy --url sqlite:./dev.sqlite3
reylo migrate new add_mission_labels --url sqlite:./dev.sqlite3
reylo migrate dev --url sqlite:./dev.sqlite3
```

After editing a typed query, run the generator from the repository root. Register new query sets in [the query manifest](../apps/host/reylo/queries.tsv). The generator deploys the schema to a disposable database. Host CI runs the same script with `--check` to verify the checked-in generated modules.

```sh
nix develop -c scripts/host-queries.sh --write
```

## Build and test

Host CI runs the deterministic Mission lifecycle tests before packaging a release. The workspace suite covers two Missions sharing a Host, Worker restart recovery, and merge. The lifecycle check also runs the Bubblewrap-backed repair and retry tests explicitly. Live provider tests remain opt-in.

Use the Forge commands for development builds inside the dev shell.

```sh
forge build --workspace --locked
forge test --fast --workspace --locked
```

Use `-p sakti-host` or `-p sakti-protocol` in place of `--workspace` to iterate in one package. The pinned Forge package supplies a matching compiler and codegen backend. Forge reports LLVM fallback for crates that need it. [Forge CLI reference](https://github.com/0xtlt/forge/blob/a0458e3e42dde5c560ee73daf07a3cab49e8cc38/docs/cli.md#forge-flags)

For a focused Host check on a busy machine, limit compilation and test execution independently. In Forge's fast runner, `--build-jobs` limits compilation and `-j` limits test processes.

```sh
forge test --fast --locked -p sakti-host --test host_db_migrations --build-jobs 2 -j 2
```

For the full Host suite under Forge, provide the Code Mode helper path. Forge can relocate the test executable, so tests cannot always find the helper beside it.

```sh
forge build --locked -p sakti-codemode-helper
SAKTI_CODEMODE_HELPER_BIN="$PWD/target/debug/sakti-codemode-helper" \
  forge test --fast --locked -p sakti-host --build-jobs 2 -j 4
```

Forge shares its artifact store across worktrees on the same machine. Keep each worktree's Cargo target directory separate. In two clean worktrees at the same commit, run the following in the first worktree and repeat in the second. The store path should match and the second build should report units from the store. If user settings choose different stores for the two paths, point both commands at the same writable store using `FORGE_STORE`.

```sh
forge store path
forge build --locked -p sakti-host --target-dir target/forge-cache-probe --explain-misses
```

For local verification, use Forge for formatting, workspace tests, and the Host build used by the smoke check. Run strict Clippy through the pinned toolchain. On this checkout, `forge clippy` can resolve a Rustup compiler older than the workspace requires.

```sh
forge fmt --all -- --check
forge test --fast --locked --workspace
nix develop .#cargo -c cargo-clippy clippy --locked --workspace --all-targets -- -D warnings
forge build --locked -p sakti-host
SAKTI_SMOKE_HOST_BIN="$PWD/target/debug/sakti-host" scripts/smoke-host.sh
```

The smoke script starts Host on an OS-assigned loopback port with a temporary data directory. It checks health, HTTP diagnostics, startup errors, and clean SIGTERM exit. On failure it prints captured Host output.

## Client setup

Install the upstream NSH 0.10.0 CLI and put it on `PATH`. Run the following from the repository root. `nsh check` generates the editor declarations under `apps/client/.nsh/`. `nsh test` uses NSH's headless runtime. [NSH installation](https://nsh.dev/docs/installation/)

```sh
nsh --version
nsh check apps/client
nsh test apps/client
nsh run apps/client --target linux
```

The default Nix shell also provides Oxfmt and Oxlint for the Client source. Run these read-only checks from the repository root:

```sh
nix develop -c oxfmt -c apps/client/.oxfmtrc.json --check apps/client/src
nix develop -c oxlint -c apps/client/.oxlintrc.json apps/client/src
```

The Client entry is `apps/client/src/App.tsx`. NSH 0.10.0 looks for `tsconfig.json` beside the entry. NSH applies TSX edits while its development session is open. The vendored NSH skills come from Longbridge's upstream revision `9f19f61b3acbdfb0b7d1dc03e4458b3e6a6400c5`. Check the generated declarations from NSH 0.10.0 when following skill examples. [Upstream skills](https://github.com/longbridge/nsh/tree/9f19f61b3acbdfb0b7d1dc03e4458b3e6a6400c5/skills) · [Upstream license](../.agents/skills/LICENSE-APACHE)

The Nix shell applies NSH 0.10.0 patches when Forge builds the generated Client runtime. They keep internal computed values out of the signal-write diagnostic, publish tab, panel, and diff state in the owning scope, and allow the Rustls deprecation at NSH's connection-local Ring fallback. The Linux patch keeps GTK user themes from adding chrome around NSH-drawn popup surfaces. Recheck the patches when updating NSH. [Runtime patches](../nix/patches)

On Linux, the terminal button or Ctrl+Backtick starts the default shell in a local Client PTY. Open the panel and run `pwd` or `stty size` to try it. Restart `scripts/dev.sh` after adding a native extension so NSH builds and links a fresh development host.

Use `~/` for imports that cross multiple parent directories. It points at Client source, with explicit aliases for shared contracts, test fixtures, and the Client theme. Keep the specific aliases before `~` in `nsh.json` because NSH tries matching aliases in order. The paths in `src/tsconfig.json` provide the same mappings for type checking.

To open the native release workspace with fixture data, run `./scripts/dev.sh --preview-release`. It starts in **Update release status**. Open the terminal with Ctrl+Backtick to see Desktop’s scripts and split group. The **Scenario** picker opens Captain conversations and other Mission stages in the standard Client. The preview uses an in-memory Host substitute and temporary Client storage. Closing the window discards preview changes.

## Check the native connection

Follow the [two-terminal launch](../README.md#quick-start) for normal use. To verify the Client lifecycle:

1. With Host stopped, launch Client and look for **Host unavailable**.
2. Start Host on its default address, then select **Check again**. Expect **Host connected**.
3. Close Client and run `curl -fsS http://127.0.0.1:47735/v1/health` to confirm Host still responds. Reopen Client while the same Host process is running and check that it connects.
4. Stop Host with Ctrl+C while Plan has a running reply, or start a new Client with the Host stopped. The open Plan screen retains its transcript while reconnecting; a fresh Client shows **Host unavailable** and **Check again**.

The Client uses NSH's default window. Its manifest allows GET on the health, Plan snapshot and Project registry paths and POST only on the registry and Plan turn submission paths.

The Client currently checks the default address. The `SAKTI_HOST_ADDR` override is for Host-only tests and diagnostics. [Health contract](architecture/protocol.md)

## Provision Vibe for global Plan

The default dev shell includes `uv`. Provision a dedicated installation and profile, not the Nix-profile executable or Electron data. For acceptance use a fresh directory and keep it through the Host restart:

```sh
export SAKTI_HOST_DATA_DIR="$(mktemp -d)"
vibe_venv="$SAKTI_HOST_DATA_DIR/harnesses/mistral-vibe/3.2.1/.venv"
uv venv --python 3.12 "$vibe_venv"
uv pip install --python "$vibe_venv/bin/python" 'mistral-vibe==3.2.1'
VIBE_HOME="$SAKTI_HOST_DATA_DIR/vibe-home" "$vibe_venv/bin/vibe-acp" --setup
```

Before launch, the Host sets `enabled_tools = ["re:^$"]`, a pattern that matches no tool names, alongside `disabled_tools = ["*"]`, `enable_connectors = false`, and `enable_mcp = false` in the dedicated profile. Vibe 3.2.1 can still advertise built-in tool schemas to the model. The Host declines ACP permission requests. The Host runs the exact managed executable directly, and an absolute `SAKTI_VIBE_ACP_BIN` can select a compatible test fixture. ACP errors appear as typed turn errors. [Tagged Vibe setup guide](https://github.com/mistralai/mistral-vibe/blob/v3.2.1/docs/acp-setup.md) · [ACP session setup](https://agentclientprotocol.com/protocol/v1/session-setup)

Before live acceptance, confirm the managed executable responds with `result.protocolVersion == 1` to ACP initialize. This checks the protocol, not provider sign-in:

```sh
printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1,"clientCapabilities":{}}}' |
  VIBE_HOME="$SAKTI_HOST_DATA_DIR/vibe-home" "$vibe_venv/bin/vibe-acp"
```

Run `scripts/smoke-plan.sh` for the credential-free test (requires Python 3.11+ for the fake fixture). For the real acceptance sequence, start `cargo run --locked -p sakti-host` and `nsh run apps/client --target linux` in separate terminals. Send a prompt with a distinctive label with zero Projects, close and reopen the Client mid-turn, and look for one completed exchange. Restart Host with the same data directory, ask for the label without repeating it, and check both exchanges in order. In both themes verify the composer, focus, Enter-to-send, long text, failure/reconnect feedback and the motion inventory.

Captain reconstructs context from completed, eligible exchanges saved by the Host. The live restart test uses the active Vibe login on a disposable Host and sends two model prompts.

```sh
export SAKTI_LIVE_VIBE_ACP="/absolute/path/to/vibe-acp"
nix develop -c forge test --locked -p sakti-host --test agent_toolkits -- \
  stock_vibe_resumes_plan_with_keyring_after_host_restart --ignored --exact
```

## Read Host logs

`./scripts/dev.sh` keeps Host data under `${XDG_DATA_HOME:-$HOME/.local/share}/sakti-code/` unless `SAKTI_HOST_DATA_DIR` is set. It prints the log path and captures Host stderr in `host.ndjson` under `${XDG_STATE_HOME:-$HOME/.local/state}/sakti-code/dev/`. The next dev Host launch moves that file to `host.previous.ndjson`, replacing the older run. Client output stays in the terminal. Dev launches gracefully replace a recognized Sakti instance on port 47735, including a suspended launch.

For a production session, start the standalone `sakti-host` and open the packaged Client. They keep production state and logs under `~/.sakti/`. [Production data paths](architecture/data.md#host-data-directory)

Run `./scripts/dev.sh --prod` to use the same Host database and Client state with a Forge debug build and the NSH development host. This mode writes to your live data, uses `~/.sakti/logs/host.ndjson` through the Host's production logger, and captures NSH dev output in `~/.sakti/logs/client/dev.log`.

The x86-64 Linux flake package builds the Host from the workspace lockfile and the NSH release runner from [its separate lockfile](../nix/client-Cargo.lock). When changing the NSH version or a native extension dependency, regenerate the runner with NSH in the default development shell and copy `apps/client/.nsh/rust/Cargo.lock` to `nix/client-Cargo.lock`. Run `nix build .#sakti` to check both production binaries.

Watch the current log while the Host runs.

```sh
tail -F "${XDG_STATE_HOME:-$HOME/.local/state}/sakti-code/dev/host.ndjson" |
  jq --unbuffered -c 'select(.level == "WARN" or .level == "ERROR")'
```

To choose your own output file, build and run the Host directly.

```sh
forge build --locked -p sakti-host -p sakti-codemode-helper
RUST_LOG=info ./target/debug/sakti-host 2>host.ndjson
```

The Host resolves `sakti-codemode-helper` beside its own executable. Keep both binaries together when moving a build.

While Host runs, use another terminal to inspect the startup event or just the bound address.

```sh
jq -c 'select(.fields.event == "host_started")' host.ndjson
jq -r 'select(.fields.event == "host_started") | .fields.address' host.ndjson
```

The Host emits one JSON record per event to stderr. Use `RUST_LOG='info,sakti_host::logging=debug'` to include HTTP reads and request starts. HTTP completion events report a generated `fields.http_request_id`, method, matched route template, status, and elapsed time. The Host keeps raw URLs, query strings, headers, and bodies out of those events.

Follow a Mission across Build, Worker, Verify, and Merge events by its ID. Worker events carry their identifiers in the active span.

```sh
jq -c --arg id '<mission-id>' 'select((.fields.mission_id // .span.mission_id) == $id)' host.ndjson
```

## Android follow-up

The Android check will use the same TSX entry on an emulator or device connected over `adb`. Install a JDK and the Android SDK with API 35, Build Tools, and Platform Tools. Follow upstream's runtime setup for the NSH 0.10.0 CLI, including the NDK and Rust target for the device ABI if you build the Android runtime from source. [NSH installation](https://nsh.dev/docs/installation/#building-the-android-runtime) · [NSH Android](https://nsh.dev/docs/android/)

The first validation should confirm the native screen renders. For a local development connection test, start Host on the default desktop port and try forwarding the device port back over USB.

```sh
adb devices
adb reverse tcp:47735 tcp:47735
cd apps/client
nsh run --target android
```

Verify that the debug runtime permits loopback HTTP and that **Host connected** appears. A shipped Android companion depends on configurable Host discovery and authenticated transport. [Architecture overview](architecture/overview.md)

### Native Project folder chooser (Linux)

The Client is a mixed NSH 0.10.0 app: NSH builds the custom host with the local `sakti-folder-picker` crate declared in `apps/client/nsh.json`. Its first check or run can take longer than the prebuilt TSX-only host. Use the default Nix dev shell (with GTK 4.14+ and WebKitGTK development inputs). In a graphical Linux session use `nsh run apps/client --target linux`; no separate picker daemon, folder-reading capability or terminal path entry is needed. Headless tests stub the module method, not a fake GTK window. Verify actual chooser cancellation, selection of a valid checkout, rejection of a non-checkout, and registration retry on Linux.

## Integrated Plan services

The Host serves Exploration lookup, Agents settings, and Mission proposal and
approval routes. Agent selection starts with discovered runtimes and defaults;
profiles are optional. The [agent-role matrix](#agent-role-matrix) separates
provider discovery from actual role authority. A positive probe is not a
successful prompt or proof of native continuation.

Completed Plan turns can prepare a structured draft proposal. Missing requirements
or ambiguous base branches can produce no proposal. The separate model pass has
no approval authority. Proposal cards appear after asynchronous preparation; only
**Approve revision** creates a Mission and queues its initial Specify turn.
Leader start failure leaves that Mission available with **Retry Leader turn**.
No Build/worktrees or repository mutations happen in this slice. The initial
Leader response is committed when its ACP attempt returns; this is not yet an
interactive follow-up Specify chat or crash-durable streamed Leader output.

The existing data-directory lock covers all service startup, migrations and
shutdown. The role tables are additive at v15. Startup interrupts running Leader attempts
and leaves queued attempts available for dispatch. Existing completed Plan history
is not retroactively sent through proposal preparation when installing the feature.

Run the assembled service smoke test inside the Cargo shell:

```sh
nix develop .#cargo -c env -u CARGO scripts/smoke-services.sh
```

It uses a deterministic ACP fixture with temporary local repositories/data and
checks proposal preparation, two-Project approval, first Leader execution,
idempotent replay, preference counters and Host restart. It needs no provider
credentials. This validates the assembled protocol, not a live provider response.

## Agent-role matrix

Use the same local Host and agent-preferences revision as for the
existing settings screen. On a supported Linux x86_64/aarch64 Host:

1. Install the pinned adapter and POST an empty body to
   `/v1/agents/{id}/probe`. Check `GET /v1/agents` for exact model/option IDs
   and `GET /v1/agent-role-capabilities` for each provider's `plan` and
   `verify` statuses. A stale/missing probe is `runtime_unavailable`;
   `authentication_required` means sign in and probe again;
   `adapter_incompatible` or `policy_unsupported` is not a login failure.
   `selection_unavailable` means recheck the saved profile/model/options.
   `authentication_unverified` still requires a fresh handshake at launch.
2. GET then PUT `/v1/agent-preferences`. Keep the existing default and pins,
   send a new request UUID and current revision, and include either or both
   role fields. Omission leaves a role unchanged; explicit null clears it.
   Each non-null field is a complete `AgentSelection`, not a profile pointer.
   For example, on a fresh unpinned Host with this configured model advertised:

   ```json
   {
     "request_id": "6e83bac4-e83e-41f8-bade-a008804efc0c",
     "expected_revision": 0, "default_selection": null, "pinned_agent_ids": [],
     "plan_selection": {
       "profile_id": null,
       "configuration": {"agent_id":"pi","model":"example/model","options":{}}
     },
     "verify_selection": null
   }
   ```

3. `POST /v1/plan/turns` freezes the selected runtime, model and options for that request, including when no Projects are selected. Each provider invocation gets the eligible completed exchanges from the Host. Failed and interrupted turns remain visible in history and stay out of the next prompt.
4. New independent review runs freeze the effective choice at queue time.
   The fallback is a fresh reviewer with the Mission's frozen Leader selection.
   Retries use their own queued binding. Rework stays with the original Leader;
   a reviewer cannot assign slices, approve a Build, or merge. Worker selection
   remains the Work Slice declaration or inherited Mission snapshot; neither
   role preference changes its permission mode.

### Production tool transport

| Runtime | Transport |
|---|---|
| Pi | Installed Pi CLI over native RPC with the Host's Code Mode extension |
| Codex | Stock `codex app-server` with the Host's session-scoped MCP tool |
| Mistral Vibe | ACP with the Host's Code Mode bridge. Workers use the verified managed Vibe installation |
| Antigravity | Deferred for Code Mode |

Captain, Onboarding, Leader, Workers, Verify and Subagents use `sakti_codemode` for Host tools. The Host binds workspace access and transition tools to the active role and operation. Verify reads pinned candidate commits and submits its verdict with a structured tool call after inspecting evidence. The Host records permission decisions, tool activity and results under that operation.

Run `codemode_captain_verify_subagents`, `worker_codemode`, `host_ws` and `work_slice_host_e2e` for credential-free checks. Worker containment checks require a Linux user systemd manager and cgroup v2.

## Use a configured Pi model in Plan or a Work Slice

Plan, Verify, and Workers use Pi's native RPC mode. The Host resolves `pi` on
its `PATH`. Set `SAKTI_PI_BIN` to an absolute executable path to select a
specific installation. In Providers, enable Pi to check that installation and
discover its models.

The Host reads `models.json` from its `PI_CODING_AGENT_DIR`, or from
`~/.pi/agent` when that variable is unset. List eligible configured models with
`GET /v1/worker-runtime-capabilities/pi/models` and select the returned
`provider/model` ID for the Pi Worker. The legacy `SAKTI_PLAN_PI_MODEL` applies when no Plan
override is set. Both launchers verify the selected model against
Pi's runtime inventory.

Sakti imports only the selected declarative model. It supports API keys set as
literals or exact environment references, HTTPS endpoints, and local loopback HTTP.
Pi receives the resolved key in its private process environment. The generated
`models.json` references that variable. Extension-defined models, command-backed
keys, and custom headers are outside this import. When a Worker continues on the same attempt, the Host supplies its saved task, worktree and eligible conversation history. Resume All leaves uncertain messages for explicit operator action.

## Use a configured Codex login in a Work Slice

On Linux with systemd containment, Full Access Workers with an explicit Codex
model and `reasoning_effort` prefer the Codex CLI on the Host's PATH. If the
Host cannot find a trusted local executable, it uses Sakti's verified managed
installation when available.

The Host reads the file-backed ChatGPT login from `CODEX_HOME` or `~/.codex`.
Each Worker receives a private copy without the refresh token. Codex manages
the original login. The Host checks the account, worktree and executable
identity before dispatching a follow-up.

## Use a configured Vibe profile in a Work Slice

Full Access Vibe Workers read model settings and the authentication mechanism
from `VIBE_HOME` or `~/.vibe`. Vibe resolves an existing OS-keyring login and
can also use API keys available in the Host environment. Each Worker keeps a
private runtime directory and uses Sakti's tool and worktree policy.

Select a model and reasoning level advertised by the managed runtime. Worker continuation uses the recorded attempt and its worktree. Resume All leaves uncertain messages for explicit operator action.

## Provision local CodeDB for Full Access Workers (Linux)

Sakti waits for the authorized CodeDB views before starting a project-scoped Code Mode turn.
The Nix package and default development shell supply the same pinned binary through
`SAKTI_CODEDB_BIN`. A manually launched Host can use the managed binary in its data directory.
This path also supplies the older Full Access Worker bridge.

With the Host stopped, select its real absolute data directory. Run as the Host user, with
a private, trusted directory and no symlinks in the installation path. These digests
come from the [0.2.5866 release assets](https://github.com/justrach/codedb/releases/expanded_assets/v0.2.5866).
The Host verifies the binary itself, not the output of an arbitrary version probe.

```sh
(
  set -eu
  umask 077
  : "${SAKTI_HOST_DATA_DIR:?set the absolute Host data directory first}"
  case "$(uname -sm)" in
    'Linux x86_64') asset=codedb-linux-x86_64
      sha=c79f0175b3e32fb45f4991bb6721b4b9ceb26419831a1baeddddf2b5c920f5d8 ;;
    'Linux aarch64') asset=codedb-linux-arm64
      sha=2d22727fc19df2e361ba200ff6fddfeaa68a32c866ea8a4bd7f74ffd2e216b54 ;;
    *) exit 1 ;;
  esac
  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT
  curl -fLsS "https://github.com/justrach/codedb/releases/download/v0.2.5866/$asset" -o "$tmp/codedb"
  printf '%s  %s\n' "$sha" "$tmp/codedb" | sha256sum -c -
  install -d -m 700 "$SAKTI_HOST_DATA_DIR/tools/bin"
  dest=$SAKTI_HOST_DATA_DIR/tools/bin/codedb
  install -m 700 "$tmp/codedb" "$dest"
  printf '%s  %s\n' "$sha" "$dest" | sha256sum -c -
  test "$("$dest" --version)" = 'codedb 0.2.5866'
)
```

The Host, Git executable, installation, data directory and linked checkout must have
trusted ownership (Host user or root) and no group/other-writable path components
except sticky root-owned ancestors such as /tmp. Use an executable filesystem, procfs,
Linux openat2, Landlock ABI 3 or newer and permission to install a seccomp filter.
An absent or mismatched pin, unsupported platform or ineligible checkout yields no
descriptor. A changed binding, denied sandbox, busy scanner or cold/failed query returns
a recoverable tool error. Use existing direct reads and scoped literal search. Do not
relax isolation to make the smoke test pass. This is not a sandbox for Full Access shell.

The first call lazily starts [upstream stdio MCP](https://github.com/justrach/codedb/blob/v0.2.5866/src/mcp.zig).
A per-checkout lock admits one scanner. Only a fresh, filtered source projection
and a private HOME under the Host's tools/codedb directory are exposed to the pin.
Git enumerates through an empty index with project ignore rules and shared info/exclude;
root .codedbignore is a separate exclusion pass. The mirror omits symlinks, hard links,
mount crossings, tagged caches, CodeDB settings/snapshots, environment files, binary
content and files larger than 2 MiB. Limits include 16,384 candidates, 64 MiB total,
128 KiB of result text and a 12-second call deadline. The bridge forces local context,
disables telemetry and denies sockets. It checks the visible paths, identities and bytes
around queries, discards racing results, and rebuilds on change. Disconnect, cancellation
or 60 seconds idle drops the scanner. Interrupted projections are discarded on the next
lease for that checkout; no inherited snapshot is considered ready.

### Opt-in real-pin smoke

After applying all three patches, run from the repository root. Use a trusted,
executable temporary filesystem for the disposable repository, two linked Worker
worktrees and copied binary. No model or provider credentials are needed.

```sh
nix develop .#cargo -c env -u CARGO cargo test --locked -p sakti-host --test codedb_bridge
nix develop .#cargo -c env -u CARGO SAKTI_TEST_CODEDB="$SAKTI_HOST_DATA_DIR/tools/bin/codedb" \
  cargo test --locked -p sakti-host --test codedb_bridge codedb_bridge_real_pin -- --ignored --exact --nocapture
```

The first command uses a controlled Python peer, not the real pin. The second launches
the Host's internal entry point, checks distinct sentinel definitions and local context,
rejects ignored and linked paths, then edits a source and checks both new and old
results. Record architecture, digest and outcome. A passing bridge smoke does not prove
Pi or Vibe model exposure, managed credentials, session restore or production enrollment.
