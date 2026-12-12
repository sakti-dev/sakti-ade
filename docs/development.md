# Development

## Development environment

The default flake shell provides Cargo, Rust, the pinned Forge wrapper, and the shared libraries for the upstream NSH 0.9.0 Linux host. On NixOS, the prebuilt host uses `nix-ld` with the libraries provided by this shell. Use a Wayland or X11 graphical session to open the native Client.

```sh
nix develop
rustc --version
forge --forge-version
forge doctor
```

For automatic activation, install direnv on the host and enable its shell hook once. In Zsh, place `eval "$(direnv hook zsh)"` in `~/.zshrc`. Review and approve `.envrc` with `direnv allow .` in each trusted worktree. With nix-direnv installed, the shell environment is cached under that worktree's `.direnv/`. [direnv setup](https://direnv.net/docs/hook.html) · [nix-direnv setup](https://github.com/nix-community/nix-direnv)

For one unattended command, use `nix develop -c` from the workspace root.

```sh
nix develop -c forge build --locked -p sakti-host
```

The default shell sets `CARGO` to the pinned Forge executable so NSH uses it for its generated Rust runners. Use `nix develop .#cargo` for the plain Host and protocol toolchain.

Without Nix, install Rust at or above the version specified in [Cargo.toml](../Cargo.toml) and a C toolchain for the Host. Install `curl` and `jq` for the Host smoke script. On Linux, the upstream NSH 0.9.0 host needs GTK 4.14 or later and WebKitGTK 6.0 runtime libraries. [Native Shell installation](https://nsh.dev/docs/installation/#linux)

## Build and test

Use the Forge commands for development builds inside the dev shell.

```sh
forge build --workspace --locked
forge test --fast --workspace --locked
```

Use `-p sakti-host` or `-p sakti-protocol` in place of `--workspace` to iterate in one package. The pinned Forge package supplies a matching compiler and codegen backend. Forge reports LLVM fallback for crates that need it. [Forge CLI reference](https://github.com/0xtlt/forge/blob/3d67651fed3d7c99d6664f549d66b2c7a3504063/docs/cli.md#forge-flags)

Forge shares its artifact store across worktrees on the same machine. Keep each worktree's Cargo target directory separate. In two clean worktrees at the same commit, run the following in the first worktree and repeat in the second. The store path should match and the second build should report units from the store. If user settings choose different stores for the two paths, point both commands at the same writable store using `FORGE_STORE`.

```sh
forge store path
forge build --locked -p sakti-host --target-dir target/forge-cache-probe --explain-misses
```

Run full workspace compatibility checks with plain Cargo, including doctests. Use `nix develop .#cargo` or unset `CARGO` before running these commands in the default shell. Clippy honors `CARGO` and expects its Cargo invocation to use the matching Rust compiler.

The direct `cargo-fmt` and `cargo-clippy` commands resolve to the tools on the dev-shell PATH. This keeps a different Rustup toolchain in Cargo’s home directory from taking precedence over the pinned tools.

```sh
cargo-fmt fmt --all -- --check
cargo-clippy clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
scripts/smoke-host.sh
```

The smoke script starts Host on an OS-assigned loopback port with a temporary data directory, reads the listening address from its startup event, tests the health route and a missing route, then verifies clean SIGTERM exit. On failure it prints any captured Host output.

## Client setup

Install the upstream NSH 0.9.0 CLI and put it on `PATH`. Run the following from the repository root. `nsh check` generates the editor declarations under `apps/client/.nsh/`. `nsh test` uses NSH's headless runtime. [NSH installation](https://nsh.dev/docs/installation/)

```sh
nsh --version
nsh check apps/client
nsh test apps/client
nsh run apps/client --target linux
```

The Client entry is `apps/client/App.tsx`. NSH applies TSX edits while its development session is open. The vendored NSH skills come from Longbridge's upstream revision `9f19f61b3acbdfb0b7d1dc03e4458b3e6a6400c5`. Check the generated declarations from NSH 0.9.0 when following skill examples. [Upstream skills](https://github.com/longbridge/nsh/tree/9f19f61b3acbdfb0b7d1dc03e4458b3e6a6400c5/skills) · [Upstream license](../.agents/skills/LICENSE-APACHE)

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

## Read Host logs

Build first so the captured log contains process output.

```sh
cargo build --locked -p sakti-host
RUST_LOG=info cargo run --quiet --locked -p sakti-host 2>host.ndjson
```

While Host runs, use another terminal to inspect the startup event or just the bound address.

```sh
jq -c 'select(.fields.event == "host_started")' host.ndjson
jq -r 'select(.fields.event == "host_started") | .fields.address' host.ndjson
```

## Android follow-up

The Android check will use the same TSX entry on an emulator or device connected over `adb`. Install a JDK and the Android SDK with API 35, Build Tools, and Platform Tools. Follow upstream's runtime setup for the NSH 0.9.0 CLI, including the NDK and Rust target for the device ABI if you build the Android runtime from source. [NSH installation](https://nsh.dev/docs/installation/#building-the-android-runtime) · [NSH Android](https://nsh.dev/docs/android/)

The first validation should confirm the native screen renders. For a local development connection test, start Host on the default desktop port and try forwarding the device port back over USB.

```sh
adb devices
adb reverse tcp:47735 tcp:47735
cd apps/client
nsh run --target android
```

Verify that the debug runtime permits loopback HTTP and that **Host connected** appears. A shipped Android companion depends on configurable Host discovery and authenticated transport. [Architecture overview](architecture/overview.md)

### Native Project folder chooser (Linux)

The Client is a mixed NSH 0.9.0 app: NSH builds the custom host with the local `sakti-folder-picker` crate declared in `apps/client/nsh.json`. Its first check or run can take longer than the prebuilt TSX-only host. Use the default Nix dev shell (with GTK 4.14+ and WebKitGTK development inputs). In a graphical Linux session use `nsh run apps/client --target linux`; no separate picker daemon, folder-reading capability or terminal path entry is needed. Headless tests stub the module method, not a fake GTK window. Verify actual chooser cancellation, selection of a valid checkout, rejection of a non-checkout, and registration retry on Linux.

## Integrated Plan services

The Host serves Exploration lookup, Agents settings, and Mission proposal and
approval routes. Agent selection starts with discovered runtimes and defaults;
profiles are optional. Only managed Mistral Vibe currently has an execution adapter.
Detected Codex/Claude installations are marked unsupported rather than launched
through another runtime. Discovery proves executable availability, not sign-in.

Completed Plan turns can prepare a structured draft proposal. Missing requirements
or ambiguous base branches can produce no proposal. The separate model pass has
no approval authority. Proposal cards appear after asynchronous preparation; only
**Approve revision** creates a Mission and queues its initial Specify turn.
Leader start failure leaves that Mission available with **Retry Leader turn**.
No Build/worktrees or repository mutations happen in this slice. The initial
Leader response is committed when its ACP attempt returns; this is not yet an
interactive follow-up Specify chat or crash-durable streamed Leader output.

The existing data-directory lock covers all service startup, migrations and
shutdown. Current schema version is 4. Startup interrupts running Leader attempts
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
