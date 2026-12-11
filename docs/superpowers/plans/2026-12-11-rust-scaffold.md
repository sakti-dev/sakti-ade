# Sakti Rust Scaffold Implementation Plan

> This plan records the original Rust UI scaffold. The Client now starts in NSH TSX. Use the [current development guide](../../development.md#client-setup) for Client setup and verification.

> **For agentic workers:** Follow [AGENTS.md](../../../AGENTS.md). Work from the shared scaffold commit and use the task checkboxes to track progress.

**Goal.** Preserve the Electron project at a verified Git checkpoint and deliver a Rust workspace that opens a native Linux Client, connects to a separately running Host, and gives parallel contributors a common code and documentation baseline.

**Architecture.** One Cargo workspace contains a platform-neutral protocol crate, the headless Host, and a Native Shell Client with a reusable Rust root. The Host owns product state and can execute on its machine. A separate Runner process will execute work near repositories on additional machines.

**Tech stack.** Rust 2024 (minimum Rust 1.97), Native Shell 0.9.0 with GTK 4.14+ on Linux, Tokio and Axum 0.8 for Host HTTP, Serde for JSON, and tracing for structured logs. Nix and direnv provide the development environment, including the `0xtlt/forge` Cargo wrapper for everyday builds. The existing Nix input lock resolves standard Rust 1.99.1 and GTK 4.24.1. Forge's Nix package provides its own matching Rust compiler and codegen backend. [NSH v0.9.0 manifest](https://raw.githubusercontent.com/longbridge/nsh/v0.9.0/Cargo.toml) · [NSH platforms](https://nsh.dev/docs/platforms/) · [Axum server API](https://docs.rs/axum/0.8.9/axum/fn.serve.html) · [Forge Nix packaging](https://github.com/0xtlt/forge/blob/3d67651fed3d7c99d6664f549d66b2c7a3504063/flake.nix#L107-L135)

## Global constraints

- Start cutover after the user authorizes the Git operations. Preserve the old checkout at branch `old` and worktree `../sakti-code-old`, including the current WIP and the Velomark gitlink. Keep the main checkout on the Electron snapshot until the Rust scaffold passes verification. Advance `main` through ordinary Git history.
- Preserve ignored local data and existing linked worktrees. Keep Electron application data separate from Rust data. The first Rust release starts with a fresh app data directory.
- Ship one real Client–Host round trip. The user can launch the Client with Host absent, start Host, connect, close and reopen the Client, and reconnect to the same running Host.
- Linux native is the first verified target. Keep the Client root reusable by NSH's Android runner. Android emulator packaging and remote connections have separate acceptance checks below.
- The scaffold serves one loopback-only read endpoint. SQLite, ACP, Mission UI, scheduler, external listeners, authentication, Runner, Android release packaging, tray controls, and CEF belong to later work. Write down their boundaries where they affect today's workspace.
- Plan is global. A Mission can include multiple Projects and has one conversation, Leader, specification, and DAG. An individual Work Slice that writes code targets one Project. Keep these decisions in the docs and defer the corresponding code until the product features land.
- Store the Cargo lock at the root. The integration owner owns dependency resolution and shared files. Platform-specific Client dependencies belong under target-specific Cargo sections. Keep Host and protocol buildable without GTK.
- Ship `flake.nix`, `flake.lock`, and `.envrc` on the shared scaffold commit. Workers use the same pinned Forge package and share its per-user artifact store on a machine. Keep each worktree's Cargo output directory separate. Use plain Cargo for the compatibility checks and the upstream NSH CLI for platform packaging.
- Use original Sakti docs. ETA at commit `1be21343e410d8c31a8f2e952d644e2e1670ad34` is the reference for organizing root guides and focused architecture pages. [ETA architecture overview](https://github.com/0xfe-project/eta/blob/1be21343e410d8c31a8f2e952d644e2e1670ad34/docs/architecture/overview.md)

## Scaffold file map

```text
Cargo.toml                                   Workspace members, Rust floor, common dependencies
Cargo.lock                                   Resolved workspace dependencies
.gitignore                                   Build, editor-local, log, and credential exclusions
flake.nix / flake.lock                       Reproducible Linux build environment
.envrc                                       Load the pinned dev shell in each worktree
apps/
  client/
    Cargo.toml                               Client dependencies and Linux entry point
    nsh.json                                 App identity, Rust root, narrow network capability
    src/
      lib.rs                                 NSH root and native status screen
      main.rs                                Linux GTK window entry point
      host_connection.rs                     Request and response interpretation
  host/
    Cargo.toml                               Host dependencies
    src/
      main.rs                                Startup, logging, listener, shutdown
      config.rs                              Settings parsing and loopback validation
      http.rs                                Health route and HTTP response
crates/
  protocol/
    Cargo.toml                               Transport-neutral dependency surface
    src/lib.rs                               Health DTO and shared constants
    tests/health_wire.rs                     Versioned JSON contract
scripts/
  smoke-host.sh                              Process start and real HTTP check
README.md                                    Product intro, quick start, doc index
AGENTS.md                                    Build checks, ownership, source of product truth
PRODUCT.md                                   Intent, workflow, scaffold vs. product milestones
DESIGN.md                                    Desktop and mobile navigation, interaction and visual tokens
GLOSSARY.md                                  Canonical product vocabulary
docs/
  development.md                             Toolchain, run/test/log recipes, Android validation
  architecture/
    overview.md                              Processes, dependency directions, launch ownership
    product-model.md                         Plan, Projects, Missions, DAG, merge semantics
    protocol.md                              Implemented endpoint and reconnect design direction
    data.md                                  Host-owned data, archive policy, spec projection
  adr/
    0006-global-plan-and-project-missions.md  Updated approved product decision
    0007-rust-client-host-and-runner.md       Updated platform and process decision
  superpowers/plans/
    2026-12-11-rust-scaffold.md               This plan and ownership map
```

Keep the old prototype, research, and earlier implementation ADRs in `old`. Reference them by branch and path in the source notes. Use ordinary file-local Rust unit tests for private config and response parsing. Add no empty domain directories or packages. Introduce them when their first implementation lands.

## Ownership and dependencies

| Task | Owner | Start after | Write scope | Evidence to return |
| --- | --- | --- | --- | --- |
| 0. Archive | Integration owner | User authorizes cutover | Git refs and the archival worktree | Archive SHA, clean archival worktree, matching gitlink |
| 1. Common base | Integration owner | 0 | Root Cargo/Nix/direnv/ignore files, protocol, initial local app manifests and entry points, this plan | Scaffold base SHA, protocol tests, GTK and Rust checks, Forge and direnv smoke |
| 2. Host | Host agent | 1 | `apps/host/src/**` | Host tests, bound loopback, live JSON response, shutdown behavior |
| 3. Client | Client agent | 1 | `apps/client/src/**`, `apps/client/nsh.json` | Client tests, Linux window, offline/retry behavior |
| 4. Product and architecture docs | Docs agent | 1 | `PRODUCT.md`, `DESIGN.md`, `GLOSSARY.md`, `docs/architecture/**`, the two listed ADRs | Doc cross-checks against the archive and interface |
| 5. Developer experience | Developer experience agent | 1 | `README.md`, `AGENTS.md`, `docs/development.md`, `scripts/smoke-host.sh` | Commands and smoke script checked against the interface |
| 6. Integrate and cut over | Integration owner | 2, 3, 4, 5 | Shared files, cross-task fixes, Git refs | Workspace checks, native smoke, archive reconfirmed, new `main` SHA |

Tasks 2–5 can start from the same SHA in isolated worktrees. Tasks 3 and 5 can use the fixture below as a stand-in for Task 2 during development. Task 6 must use the real Host. Agents own only their listed files and commit by task. A needed dependency or shared-contract change goes to the integration owner, who applies the change to the common base or coordinates its merge. Agent reports include commit SHA, touched files, commands and results, and any validation still outstanding.

## Shared contract

| Item | Value |
| --- | --- |
| Cargo package names | `sakti-client`, `sakti-host`, `sakti-protocol` |
| Default listen address | `127.0.0.1:47735` |
| Host override | `SAKTI_HOST_ADDR`, a numeric loopback socket address, including port `0` for an OS-assigned test port |
| Host probe | `GET /v1/health` → `200`, JSON `{"protocol_version":1,"status":"ok"}` |
| Failure behavior | Missing route → `404`. Invalid config or bind conflict → nonzero exit with an actionable diagnostic |
| Startup event | NDJSON on stderr with `.fields.event == "host_started"` and `.fields.address` set to the actual bound socket address |
| Client status | `Checking connection…`, `Host connected`, `Host unavailable`, `Invalid Host response`, `Incompatible Host version` |
| Client application identity | Window title `Sakti Code`. Provisional local app ID `dev.sakti.code`, subject to naming review before distribution |

There is no implicit Host startup or shutdown on Client open or close. The Client checks the fixed default endpoint when its root opens and gives the user a `Check again` action. Server versions other than 1 are incompatible with this Client. A failure keeps the window usable and the check repeatable. No project, system path, credential, or user data is included in the response.

### Task 0. Archive the Electron checkout

Owned by the integration owner. Treat the current WIP as a checkpoint. Record old test results if run and keep unfinished old work identifiable.

- [ ] **Inspect before staging.** Verify branch and status, inspect the staged and unstaged diffs and the untracked path list, and review the old repo's rules before committing. Keep ignored directories and credentials out of the commit. Check whether anyone has changed files during the snapshot. The work already on `main` includes Pino logging WIP, product ADRs, prior orchestration plans and research, and this plan.
- [ ] **Check the archive destination and submodule.** Confirm that `old` and `../sakti-code-old` are free, and inspect `git -C vendor/velomark status --short --untracked-files=all` and `git submodule status -- vendor/velomark`. The current gitlink is `cb40cf90a6bd7c99e59b1dfa779077a4720ffff5`. The current submodule checkout also has ignored build artifacts. Leave them in place and avoid a forced deinit or cleanup.
- [ ] **Commit and create the linked worktree.** Use the staged review to verify what will be archived, then run these commands from `main` after authorization.

```sh
set -eu
git add -A
git diff --cached --check
git diff --cached --stat
```

Review the staged diff, then commit and verify the archive from the same checkout.

```sh
set -eu
git commit -m "chore: checkpoint Electron workspace before Rust rewrite"
git worktree add -b old ../sakti-code-old HEAD
git -C ../sakti-code-old submodule update --init -- vendor/velomark
test "$(git rev-parse main)" = "$(git -C ../sakti-code-old rev-parse HEAD)"
test "$(git rev-parse old:vendor/velomark)" = "$(git -C ../sakti-code-old/vendor/velomark rev-parse HEAD)"
test -z "$(git status --porcelain --untracked-files=all)"
test -z "$(git -C ../sakti-code-old status --porcelain --untracked-files=all)"
```

If the submodule source is unavailable, run `git -C ../sakti-code-old -c protocol.file.allow=always -c submodule.vendor/velomark.url="$PWD/vendor/velomark" submodule update --init -- vendor/velomark` from the original checkout and compare the same commit. If an archive check fails, fix it before Task 1. `old` and its linked worktree share the same Git object store.

### Task 1. Set up the common base

Owned by the integration owner. This task provides the workspace structure and compiling entry points. Host and Client agents replace the initial entry points in Tasks 2 and 3.

- [ ] **Make a temporary integration checkout at the archive SHA.** Use a separate linked worktree so the original checkout stays usable. Use the branch and path below if they are free. Remove the tracked Electron tree in the integration checkout, where the old submodule has not been initialized. Restore the plan, tracked `.envrc`, and pinned Nix lock from the archive.

```sh
set -eu
git worktree add -b rust-scaffold ../sakti-rust-scaffold old
cd ../sakti-rust-scaffold
git rm -r -- .
git restore --source=old --staged --worktree -- \
  .envrc flake.lock docs/superpowers/plans/2026-12-11-rust-scaffold.md
```

- [ ] **Set the root workspace and dependency versions.** Use a single root lock. Declare `sakti-protocol` as a path dependency in the workspace. Record dependency versions from the generated NSH template and keep its entire NSH dependency set on the same release. Match the locally tested Nix Rust toolchain. Without Nix, use Rust 1.97 or newer plus the system GTK development libraries.

```toml
[workspace]
members = ["apps/client", "apps/host", "crates/protocol"]
resolver = "3"

[workspace.package]
version = "0.1.0"
edition = "2024"
rust-version = "1.97"
publish = false

[workspace.dependencies]
sakti-protocol = { path = "crates/protocol" }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
axum = "0.8"
tokio = { version = "1", features = ["macros", "rt-multi-thread", "net", "signal"] }
tracing = "0.1"
tracing-subscriber = { version = "0.3", features = ["env-filter", "json"] }
```

The resolved dependency set must build with the declared Rust floor, or update the floor and docs together before dispatch. Keep existing ignore coverage for local runtime paths such as `.direnv/`, `.scratch/`, `.logs/`, and `node_modules/`. Add `target/`, `.nsh/`, `*.apk`, `*.log`, and untracked local env files. Add `!/.envrc` so Git tracks the root activation file even where a developer's global ignore list includes it. Cover retained paths from the Electron checkout, including `/vendor/velomark/` after its tracked gitlink is removed. Check other existing ignored paths before cutover so the new workspace does not pick them up as source.

- [ ] **Pin the Linux development shell and Forge.** Start with this `flake.nix`. Keep the current `nixpkgs` and `flake-utils` revisions. Stage the new `flake.nix` with `git add -- flake.nix`, extend the archived `flake.lock` with `nix flake lock`, and review the added Forge input and its Rust overlay. `pkgs.forge` is the wrapped package. Its pinned `FORGE_CARGO`, `FORGE_RUSTC`, and `FORGE_BACKEND` select a matching nightly ABI. Leave those wrapper defaults intact. Update Forge by selecting and testing a new input commit, then committing the updated lock. [Forge wrapper source](https://github.com/0xtlt/forge/blob/3d67651fed3d7c99d6664f549d66b2c7a3504063/flake.nix#L107-L135)

```nix
{
  description = "Sakti Rust development environment";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
    forge = {
      url = "github:0xtlt/forge/3d67651fed3d7c99d6664f549d66b2c7a3504063";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = { nixpkgs, flake-utils, forge, ... }:
    flake-utils.lib.eachSystem [ "x86_64-linux" "aarch64-linux" ] (system:
      let
        pkgs = import nixpkgs {
          inherit system;
          overlays = [
            # Match the native libraries selected by the nixpkgs Cargo hooks.
            (final: prev: forge.overlays.default (final // {
              makeRustPlatform = toolchain:
                let platform = final.makeRustPlatform toolchain;
                in platform // {
                  buildRustPackage = args: platform.buildRustPackage (args // {
                    nativeBuildInputs = (args.nativeBuildInputs or []) ++ [ final.pkg-config ];
                    buildInputs = (args.buildInputs or []) ++ [ final.zstd final.aws-lc ];
                  });
                };
            }) prev)
          ];
        };
        shell = extras: pkgs.mkShell {
          packages = (with pkgs; [
            rustc cargo rustfmt clippy git pkg-config clang curl jq python3
          ]) ++ extras;
          buildInputs = [ pkgs.gtk4 ];
        };
      in {
        devShells.default = shell [ pkgs.forge ];
        devShells.cargo = shell [];
      });
}
```

- [ ] **Load the environment through direnv.** Put these lines in `.envrc`. On machines with direnv, the developer enables the host shell hook once (for Zsh, `eval "$(direnv hook zsh)"` in `~/.zshrc`) and runs `direnv allow .` in each trusted checkout. On NixOS, the existing machine configuration can provide direnv and nix-direnv. Headless agents can run `nix develop -c` directly. `nix-direnv` can cache shell evaluation in `.direnv/`. Forge's build artifact store has a separate lifetime and is shared across worktrees. [direnv shell hooks](https://direnv.net/docs/hook.html) · [direnv `use flake`](https://direnv.net/man/direnv-stdlib.1.html) · [nix-direnv](https://github.com/nix-community/nix-direnv#integrating-with-a-existing-flake)

```sh
watch_file flake.nix flake.lock
use flake
```

- [ ] **Write the contract test first.** Put the following in `crates/protocol/tests/health_wire.rs` with `serde_json` as a dev dependency. Confirm the test initially fails because the types are missing.

```rust
use sakti_protocol::HealthResponse;

#[test]
fn health_wire_format_is_stable() {
    let expected = serde_json::json!({"protocol_version": 1, "status": "ok"});
    let ready = HealthResponse::ready();
    assert_eq!(serde_json::to_value(&ready).unwrap(), expected);
    assert_eq!(serde_json::from_value::<HealthResponse>(expected).unwrap(), ready);
}
```

- [ ] **Implement the protocol and freeze the interface.** Put this in `crates/protocol/src/lib.rs`. Set `serde.workspace = true` as the protocol's sole normal dependency.

```rust
use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: u16 = 1;
pub const HEALTH_PATH: &str = "/v1/health";
pub const DEFAULT_HOST_ADDR: &str = "127.0.0.1:47735";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostStatus {
    Ok,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthResponse {
    pub protocol_version: u16,
    pub status: HostStatus,
}

impl HealthResponse {
    pub const fn ready() -> Self {
        Self {
            protocol_version: PROTOCOL_VERSION,
            status: HostStatus::Ok,
        }
    }
}
```

- [ ] **Prepare both app manifests and check NSH on Linux.** Use the tagged CLI's `nsh init <new-directory> --template rust` in a temporary directory to establish the Rust manifest and GTK launcher pattern, then adapt it into `apps/client`. Set the Client crate name and app ID, declare `sakti-protocol` and `serde_json`, and keep `nsh-platform-linux` target-specific. Use a root that renders `Sakti Code` to check launch. Add Axum, Tokio, tracing, tracing-subscriber, and `sakti-protocol` to the Host manifest, with an initial empty `fn main() {}`. Use the tagged NSH CLI and release toolchain. [NSH Rust setup](https://nsh.dev/docs/rust/) · [NSH GTK launcher example](https://github.com/longbridge/nsh/blob/v0.9.0/examples/tasks-rs/src/main.rs)
- [ ] **Verify and commit the common base.** Stage `flake.nix`, `flake.lock`, and `.envrc` so Nix sees the new files through Git. Run the environment checks below. Expect standard Rust at the locked version, GTK at 4.14 or later, and `forge doctor` to confirm the configured backend works with its bundled compiler. Run `cargo test -p sakti-protocol`, `forge test --fast --locked -p sakti-protocol`, and `cargo check --workspace` in the dev environment. Check that GTK opens the native window using `cargo run -p sakti-client`. Check the protocol dependency tree with `cargo tree -p sakti-protocol --edges normal`. Commit both lockfiles and share the local commit SHA with task owners.

```sh
set -eu
nix flake check --all-systems --no-build --no-update-lock-file
nix develop --no-update-lock-file -c rustc --version
nix develop --no-update-lock-file -c pkg-config --modversion gtk4
nix develop --no-update-lock-file -c forge --forge-version
nix develop --no-update-lock-file -c forge doctor
direnv allow .
direnv exec . forge --forge-version
```

### Task 2. Implement the standalone Host

**Consumes.** `sakti_protocol::{DEFAULT_HOST_ADDR, HEALTH_PATH, HealthResponse}`.

**Produces.** Binary `sakti-host` and the shared HTTP and logging contract. Internals `config::parse_listen_addr(&str) -> Result<SocketAddr, String>` and `http::router() -> axum::Router` stay crate-local.

- [ ] **Write config tests.** In `apps/host/src/config.rs`, add these cases, then run `cargo test -p sakti-host`. The parser accepts numeric IPv4 and IPv6 loopback, rejects unspecified and externally reachable IPs, and accepts port zero. Missing env uses the shared default. An env var present with an empty or invalid value is an error.

```rust
#[test]
fn listener_accepts_local_addresses_only() {
    for value in ["127.0.0.1:0", "[::1]:47735"] {
        assert!(parse_listen_addr(value).is_ok(), "{value}");
    }
    for value in ["0.0.0.0:47735", "[::]:47735", "192.0.2.1:47735", "localhost:47735", ""] {
        assert!(parse_listen_addr(value).is_err(), "{value}");
    }
}
```

- [ ] **Implement parsing and HTTP routing.** Parse to `SocketAddr` and validate `addr.ip().is_loopback()` before bind. Report invalid configuration as an input error that names `SAKTI_HOST_ADDR`. Use this router in `apps/host/src/http.rs`.

```rust
use axum::{Json, Router, routing::get};
use sakti_protocol::{HEALTH_PATH, HealthResponse};

pub(crate) fn router() -> Router {
    Router::new().route(HEALTH_PATH, get(|| async { Json(HealthResponse::ready()) }))
}
```

- [ ] **Wire the process entry point.** In `main.rs`, initialize `tracing_subscriber::fmt().json().with_writer(std::io::stderr)` with `RUST_LOG` and an `info` default. Bind with `tokio::net::TcpListener::bind(addr).await`, read `listener.local_addr()`, and emit `tracing::info!(event = "host_started", address = %bound, "Host listening")` after bind succeeds. Serve with `axum::serve(listener, http::router()).with_graceful_shutdown(shutdown_signal()).await`. On Linux support Ctrl+C and SIGTERM, using `tokio::signal::ctrl_c` and `tokio::signal::unix`. A startup or serve failure exits nonzero and writes the cause. Keep JSON output for normal events.
- [ ] **Verify and commit.** Run package tests and Clippy. Start the binary, use `curl -fsS http://127.0.0.1:47735/v1/health | jq -e '.protocol_version == 1 and .status == "ok"'`, check a missing route returns 404, then stop it and verify it exits. Start a second Host with the same occupied address and verify its failure names the bind problem. Commit only Host source files.

### Task 3. Implement the Native Shell Client

**Consumes.** Shared endpoint and DTO; NSH 0.9.0 root and Linux launcher from Task 1.

**Produces.** Binary `sakti-client`, reusable crate root `sakti_client::App`, and the five visible connection states. Keep networking in `host_connection.rs` with `ConnectionStatus` and a pure response decoder.

- [ ] **Write the response mapping test.** In `host_connection.rs`, use the cases below. Map transport failure and non-200 HTTP to `Unavailable`. Map malformed or unknown payloads to `InvalidResponse` and protocol mismatches on well-formed payloads to `IncompatibleVersion`.

```rust
#[test]
fn interprets_health_status() {
    assert_eq!(decode(200, r#"{"protocol_version":1,"status":"ok"}"#), ConnectionStatus::Connected);
    assert_eq!(decode(200, r#"{"protocol_version":2,"status":"ok"}"#), ConnectionStatus::IncompatibleVersion);
    assert_eq!(decode(200, "{}"), ConnectionStatus::InvalidResponse);
    assert_eq!(decode(200, "<html>"), ConnectionStatus::InvalidResponse);
    assert_eq!(decode(503, ""), ConnectionStatus::Unavailable);
}
```

- [ ] **Wire actual networking and feedback.** Form the endpoint as `format!("http://{DEFAULT_HOST_ADDR}{HEALTH_PATH}")`. In an NSH task, call `fetch`, then `decode(response.status(), &response.text())` on success and return `Unavailable` on request error. Deserialize with `serde_json::from_str::<HealthResponse>` and check the shared protocol version. In the root, store one reactive status, run the initial check, and expose `Check again`. Keep only one request in flight and attach the task to the component lifecycle so closing the window cancels the probe. Keep typography and controls keyboard-accessible. No tabs or mock project data are required by this screen. [NSH Rust networking](https://nsh.dev/docs/networking/#from-rust-components)
- [ ] **Keep the portable Client root.** Use `#[component]` on the Rust root and the NSH-generated bootstrap. Keep Linux window setup in `main.rs`. Give the NSH CLI runner a matching identity, permission to open one normal window, and an explicit network grant for `http://127.0.0.1:47735/v1/health` with method GET. The direct Cargo launcher fixes the probe to the same URL in Rust. Test the NSH CLI launch separately so it consumes `nsh.json`.

```json
{
  "name": "Sakti Code",
  "id": "dev.sakti.code",
  "appearance": "system",
  "rust": ".",
  "root": "App",
  "capabilities": {
    "windows": {"kinds": ["normal"], "levels": ["normal"], "max": 1},
    "network": {
      "http": [
        {"host": "127.0.0.1", "port": 47735, "schemes": ["http"], "paths": ["/v1/health"], "methods": ["GET"]}
      ]
    }
  }
}
```

- [ ] **Check the app before the real Host is ready.** On the default port, serve the fixture below, run `cargo run -p sakti-client` in the GTK environment, and confirm `Host connected`. Stop the fixture, press `Check again`, and confirm `Host unavailable`. Run `cargo test -p sakti-client` and package Clippy. The real end-to-end test is Task 6. Commit Client files.

```sh
sakti_fixture_dir="$(mktemp -d)"
mkdir -p "$sakti_fixture_dir/v1"
printf '%s\n' '{"protocol_version":1,"status":"ok"}' >"$sakti_fixture_dir/v1/health"
python3 -m http.server 47735 --bind 127.0.0.1 --directory "$sakti_fixture_dir"
```

### Task 4. Write the product and architecture documents

**Sources.** Read `old:PRODUCT.md`, `old:DESIGN.md`, `old:GLOSSARY.md`, `old:docs/adr/0006-global-plan-and-project-missions.md`, `old:docs/adr/0007-rust-desktop-host-and-daemon.md`, and the old prototype as a design reference. `git show old:<path>` works from any linked checkout. The product decisions below resolve the proposed old wording.

- [ ] **Write the three root product docs.** `PRODUCT.md` describes a native Rust client for the global Plan and Missions, with desktop first and Android as a companion client. `GLOSSARY.md` defines Project, Plan, Shared Goal, Mission, Leader, Worker, Work Slice, Host, Runner, and Harness. Distinguish a Worker agent session from the Runner process that can execute it. `DESIGN.md` retains the old dark-first tokens, 40 px desktop header, permanent Chat tab, Project dock, Archived, and Files/Context inspector. The dock filters Missions by participating Project while retaining one global Plan and one identity per Mission. Android uses a project/Mission list and dedicated chat, progress, and review screens.
- [ ] **Write the architecture overview and process ADR.** Draw the dependency arrows `Client → protocol ← Host` and show the future Runner connecting to the Host. Describe Host local execution, optional remote execution, independent Client/Host lifecycle, and the future desktop tray. Keep GTK, Android, and platform UI dependencies out of Host and protocol. Record Linux as the first delivered platform and the reusable Rust root as the Android seam.
- [ ] **Write the product model and product ADR.** Cover Plan before Project registration, scoped read-only exploration, the Shared Goal relationship for independently shippable proposals, one approval of repository scope and branches, and scope expansion through approval. Place Specify within Mission. Show one Mission DAG with Project-targeted Work Slices and a shared acceptance check. Explain **Verify/Adversarial Review → In Review → Done**, per-repository merge outcomes, stopping at the first failure, Conflict Recovery, targeted retries, and re-verification on behavior or contract changes. A successful merge in one repo remains recorded during recovery. A Mission reaches Done once the required merges and shared acceptance criteria are satisfied.
- [ ] **Write data and protocol docs.** `data.md` defines future Host-owned SQLite and the canonical Markdown spec under the Host data directory at `missions/<mission-id>/`. After Build approval, each Mission worktree gets the applicable revision under `.agents/missions/<slug>/`, with local copies excluded from normal repo changes by default and explicitly includable when intended. Describe fresh Rust app data and Electron data retained separately. `protocol.md` documents the exact current GET response, error cases, loopback bind, and version check. Record future push updates and reconnecting from durable state without freezing speculative endpoints or wire types.
- [ ] **Verify and commit docs.** Validate relative links with `git ls-files` and existence checks. Make sure older ADRs are referenced as archive sources and that no planned capability reads as shipped. Commit the files owned by this task.

### Task 5. Write the developer workflow and smoke check

**Consumes.** Launch commands, package names, and the structured startup contract. Apply the writing-for-agents skill when authoring `AGENTS.md`.

- [ ] **Write onboarding docs.** `README.md` gives the dev-shell quick start, two-terminal launch, repo map, and links into focused docs. `AGENTS.md` lists source-of-truth docs, package boundaries, exact checks, and how to read structured startup logs. Rewrite the old TypeScript commands for Rust. Preserve the current code discovery guidance where the configured tools remain available. `docs/development.md` covers both Nix and non-Nix setup, the need for a GTK graphical session to open the window, expected connect/retry results, and a log recipe using `cargo run --quiet --locked -p sakti-host 2>host.ndjson` and `jq -c 'select(.fields.event == "host_started")' host.ndjson`. Build first for a log containing only process output.
- [ ] **Document the agent build loop.** After `direnv allow .`, run `forge build --workspace --locked` and `forge test --fast --workspace --locked`. Scope iterating agents to their package with `-p sakti-host`, `-p sakti-client`, or `-p sakti-protocol`. For unattended commands, use the dev shell directly, for example `nix develop -c forge build --locked -p sakti-host`. Document plain `cargo test --locked --workspace` as the full compatibility check including doctests. Forge can fall back to LLVM for individual crates and reports those cases in its output. `forge doctor` checks the backend setup. [Forge CLI and fallback behavior](https://github.com/0xtlt/forge/blob/3d67651fed3d7c99d6664f549d66b2c7a3504063/docs/cli.md#forge-flags)
- [ ] **Add `scripts/smoke-host.sh`.** Build `cargo build --locked -p sakti-host`. Run against the built binary, respecting Cargo's target directory using `cargo metadata --no-deps --format-version 1 | jq -r .target_directory`. Redirect logs to a temporary directory. Start with `SAKTI_HOST_ADDR=127.0.0.1:0 RUST_LOG=info`. Wait at most 10 seconds for `host_started`, checking that the child process has not exited. Parse the address from JSON, then probe the real endpoint with `curl --max-time 2 -fsS`. Assert the shared JSON fields and 404 for a nonexistent path. Send SIGTERM, verify the child exits within 10 seconds, reap it, and remove the test directory on exit. Keep the process ID local to this script and show captured diagnostics on failure. Example contract extraction and assertion follows.

```sh
jq -r 'select(.fields.event == "host_started") | .fields.address' "$sakti_host_log"
curl --max-time 2 -fsS "http://$sakti_bound_address/v1/health" \
  -o "$sakti_response_file"
jq -e '.protocol_version == 1 and .status == "ok"' "$sakti_response_file"
```

- [ ] **Document Android follow-on validation.** Record the Android SDK, NDK, JDK, adb/emulator, and the tagged NSH CLI and Android runtime setup for Linux. The first platform test opens the same Rust root using `nsh run --target android` from `apps/client`. For a development-only Host round trip, validate `adb reverse tcp:47735 tcp:47735` and debug cleartext behavior against the NSH Android runtime before documenting it as working. Product remote use requires configurable Host discovery and authenticated transport. [NSH installation](https://nsh.dev/docs/installation/) · [NSH Android](https://nsh.dev/docs/android/)
- [ ] **Verify and commit.** Run `sh -n scripts/smoke-host.sh`, check instructions against the shared contract, and commit the owned files. Run the smoke script against the real Host once Task 2 is available, or leave that check to Task 6.

### Task 6. Integrate and verify before advancing main

Owned by the integration owner. Merge task commits into `rust-scaffold`; update root lock and manifests together if needed.

- [ ] **Verify independent headless builds.** Run the commands inside the dev shell, then run the same two package checks with a Rust environment that lacks GTK. Their Cargo dependency trees must contain no NSH or GTK packages.

```sh
set -eu
cargo check --locked -p sakti-host -p sakti-protocol
cargo tree --locked -p sakti-host -p sakti-protocol
cargo-fmt fmt --all -- --check
cargo-clippy clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
scripts/smoke-host.sh
git diff --check old..HEAD
```

- [ ] **Verify Forge and shared worktree caching.** Run `forge build --workspace --locked` and `forge test --fast --workspace --locked` on the integrated scaffold. Create two clean linked worktrees at that same commit and compare `forge store path` in both. The default is Forge's per-user store. Use the same writable `FORGE_STORE` for both commands if local developer settings map each path to a different store. Run the commands below from each worktree in order. Each worktree has its own empty `target/forge-cache-probe`; the second build must report units reused from the store. Record the hit count and any fallback warnings. Use the miss explanations to diagnose a zero-hit run. [Forge store and cache diagnostics](https://github.com/0xtlt/forge/blob/3d67651fed3d7c99d6664f549d66b2c7a3504063/docs/cli.md#forge-store)

```sh
set -eu
nix develop --no-update-lock-file -c forge store path
nix develop --no-update-lock-file -c forge build --locked -p sakti-host \
  --target-dir target/forge-cache-probe --explain-misses
```

- [ ] **Verify the native lifecycle.** With Host stopped, open Client and observe `Host unavailable`. Start `cargo run --locked -p sakti-host`, press `Check again`, and observe `Host connected`. Close Client, confirm the endpoint still responds and the Host PID is unchanged, reopen Client, and confirm it reconnects. With Host up, also launch `nsh run --target linux` from `apps/client` and verify that the CLI runner connects. Stop Host, repeat the check, and confirm the failure display. Verify via the native window. Keep actual command output and observations in the handoff.
- [ ] **Verify docs and tracked tree.** Confirm each documented entry point and link, and make sure the tree contains only the intended Rust scaffold and docs. Compare the archive worktree and gitlink again. Check that original `main` still points to the archive checkpoint and has no new tracked or untracked edits before changing it.
- [ ] **Advance main.** From the original checkout, fast-forward using `git -c submodule.recurse=false merge --ff-only rust-scaffold`. Leave ignored artifacts in place. If an existing artifact or local path blocks checkout, inspect the exact path and preserve its contents before retrying. Verify `git status --short --branch`, both branch SHAs, the `old` worktree's status, and the smoke script from the new `main`. Report any retained ignored directories that matter for using the checkout. Keep the archived worktree available.

## Next work after scaffold

Use the new directory boundaries when assigning these deliverables. Each wave adds code when its input interfaces are ready.

- Use [rust-best-practices](../../../.agents/skills/rust-best-practices/SKILL.md) for Rust implementation and refactoring. Keep the Host application code direct and give shared protocol types explicit contracts.
- Pair it with [rust-review](../../../.agents/skills/rust-review/SKILL.md) for read-only reviews of Rust changes. Lead with correctness and soundness, cite each finding, and verify with the workspace commands in [AGENTS.md](../../../AGENTS.md#verify-changes).
- Use [rust-port](../../../.agents/skills/rust-port/SKILL.md) with `rust-best-practices` when deliberately carrying behavior over from `old`. Establish parity with the original inputs and tests before translating the implementation.

| Wave | Split and dependency | Acceptance |
| --- | --- | --- |
| 1. Local Plan conversation | Agree on the [Client–Host contract](2026-12-11-local-plan-conversation.md) before assigning the Rust Host and NSH Client work to Dot. Integrate Vibe ACP with an isolated Host data directory. | Send a message with zero Projects. Close the Client during the turn and reopen it to see the reply. Restart the Host, reopen the same conversation, and send a follow-up that uses the earlier exchange. |
| 2. Project and Mission | Freeze Project identity, Mission scope, and revision IDs. Extend global Plan with Project registration, scoped exploration, and a Mission proposal. One agent owns registration and worktrees, another owns approval and specification projection, and Client takes navigation and views after agreeing the DTOs. | From global Plan, approve one Mission across two local repos, see it under both Projects, and use one Mission conversation and shared specification. Read repo-specific context from each worktree. |
| 3. Build, Verify, merge | Freeze attempt lifecycle and merge result types. Scheduler, verification/recovery, and Client review UI each own distinct modules. Reuse the old orchestration tests and research as regression cases. | Cross-repo dependencies release in order. Host restart keeps attempts recoverable, including Adversarial Review via Resume All. A merge conflict preserves already-merged repos and blocks Done until the remaining work passes. |
| 4. Remote Runner | Extract the proven local execution interface into a shared crate. Split Host enrollment and scheduling, Runner execution, and Client connection UX after locking authentication and reconnect behavior. | Run a real turn and worktree check on one remote machine. Reconnect after a temporary disconnect. Then complete a Mission whose repos run on different machines. |
| Android companion | Toolchain and root rendering can be tested after scaffold. Product flows use the same Host contract and need authenticated remote Client access. | Launch on emulator/device, connect to the same Host as desktop, reopen the same Mission, and perform a supported user action without creating a second scheduler or database. |
