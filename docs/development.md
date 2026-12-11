# Development

## Development environment

The flake provides Cargo, Rust, GTK, build tools, and the pinned Forge wrapper on x86-64 and ARM64 Linux. Use a Wayland or X11 graphical session to open the native Client.

```sh
nix develop
rustc --version
pkg-config --modversion gtk4
forge --forge-version
forge doctor
```

For automatic activation, install direnv on the host and enable its shell hook once. In Zsh, place `eval "$(direnv hook zsh)"` in `~/.zshrc`. Review and approve `.envrc` with `direnv allow .` in each trusted worktree. With nix-direnv installed, the shell environment is cached under that worktree's `.direnv/`. [direnv setup](https://direnv.net/docs/hook.html) · [nix-direnv setup](https://github.com/nix-community/nix-direnv)

For one unattended command, use `nix develop -c` from the workspace root.

```sh
nix develop -c forge build --locked -p sakti-host
```

Use `nix develop .#cargo` to load the plain Cargo shell without building Forge. It includes the GTK development libraries for the native Client.

Without Nix, install Rust at or above the version specified in [Cargo.toml](../Cargo.toml), a C toolchain with Clang, `pkg-config`, and GTK 4.14 or later development libraries. Install `curl` and `jq` for the Host smoke script. Use standard Cargo for builds and tests. A headless Host-only setup can skip GTK. [Native Shell installation](https://nsh.dev/docs/installation/#linux)

## Build and test

Use the Forge commands for development builds inside the dev shell.

```sh
forge build --workspace --locked
forge test --fast --workspace --locked
```

Use `-p sakti-client`, `-p sakti-host`, or `-p sakti-protocol` in place of `--workspace` to iterate in one package. The pinned Forge package supplies a matching compiler and codegen backend. Forge reports LLVM fallback for crates that need it. [Forge CLI reference](https://github.com/0xtlt/forge/blob/3d67651fed3d7c99d6664f549d66b2c7a3504063/docs/cli.md#forge-flags)

Forge shares its artifact store across worktrees on the same machine. Keep each worktree's Cargo target directory separate. In two clean worktrees at the same commit, run the following in the first worktree and repeat in the second. The store path should match and the second build should report units from the store. If user settings choose different stores for the two paths, point both commands at the same writable store using `FORGE_STORE`.

```sh
forge store path
forge build --locked -p sakti-host --target-dir target/forge-cache-probe --explain-misses
```

Run full workspace compatibility checks with plain Cargo, including doctests.

The direct `cargo-fmt` and `cargo-clippy` commands resolve to the tools on the dev-shell PATH. This keeps a different Rustup toolchain in Cargo’s home directory from taking precedence over the pinned tools.

```sh
cargo-fmt fmt --all -- --check
cargo-clippy clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
scripts/smoke-host.sh
```

The smoke script starts Host on an OS-assigned loopback port, reads the listening address from its startup event, tests the health route and a missing route, then verifies clean SIGTERM exit. On failure it prints any captured Host output.

## Check the native connection

Follow the [two-terminal launch](../README.md#quick-start) for normal use. To verify the Client lifecycle:

1. With Host stopped, launch Client and look for **Host unavailable**.
2. Start Host on its default address, then select **Check again**. Expect **Host connected**.
3. Close Client and run `curl -fsS http://127.0.0.1:47735/v1/health` to confirm Host still responds. Reopen Client while the same Host process is running and check that it connects.
4. Stop Host with Ctrl+C, then select **Check again** in Client. Expect **Host unavailable**.

For the Native Shell launcher, install the upstream NSH CLI matching the Client dependency, verify it with `nsh --version`, then run `nsh run --target linux` from `apps/client` with Host running. The CLI reads `nsh.json` and mounts the Rust root in a native window. [NSH Rust development](https://nsh.dev/docs/rust/)

The NSH development runner compiles extra platform features on its first launch. The Client grants one normal window and a GET request to the loopback health endpoint in `nsh.json`. Keep both grants when changing the launcher configuration.

The Client currently checks the default address. The `SAKTI_HOST_ADDR` override is for Host-only tests and diagnostics. [Health contract](architecture/protocol.md)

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

The Android check will use the same Rust root on an emulator or device connected over `adb`. Install a JDK and the Android SDK with API 35, Build Tools, Platform Tools, and an NDK. Add the Rust target for the device ABI, such as `aarch64-linux-android` for ARM64 or `x86_64-linux-android` for an x86-64 emulator. On Linux, check out the NSH tag matching the Client dependency and run `cargo build -p nsh-cli` and `cargo xtask android --dev` in that checkout. Put the built NSH CLI on `PATH` and follow the upstream runtime setup. [NSH installation](https://nsh.dev/docs/installation/#building-the-android-runtime) · [NSH Android](https://nsh.dev/docs/android/)

The first validation should confirm the native screen renders. For a local development connection test, start Host on the default desktop port and try forwarding the device port back over USB.

```sh
adb devices
adb reverse tcp:47735 tcp:47735
cd apps/client
nsh run --target android
```

Verify that the debug runtime permits loopback HTTP and that **Host connected** appears. A shipped Android companion depends on configurable Host discovery and authenticated transport. [Architecture overview](architecture/overview.md)
