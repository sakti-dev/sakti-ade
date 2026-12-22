# Sakti Code agent instructions

## Implementation requires an explicit command

Start coding only when the user explicitly asks for implementation. Keep questions, roadmap discussions, and planning requests within investigation and documentation. Wait for an explicit implementation command before editing source, tests, or build configuration, or delegating those changes to another agent.

## Phase skills

- Specify loads `grill-with-docs`, then `codebase-design`, then `to-spec` and `to-tickets`. Run `setup-matt-pocock-skills` first when the issue tracker is not yet configured.
- Desktop work, anything under `apps/client`, additionally loads the `nsh` skill, plus `nsh-design-guides` for visible UI.
- Rust work, anything under `apps/host` or `crates/`, additionally loads `rust-best-practices`.
- Build loads `tdd`, plus `codebase-design` when restructuring module interfaces.
- Verify loads `code-review`, plus `rust-review` for Rust diffs and `nsh-design-guides` for Client UI diffs.

Follow [COMMITS.md](.agents/references/COMMITS.md) after integrating a Dot implementation.

## Work in the workspace

1. Load the pinned environment with `nix develop` or approve the trusted worktree with `direnv allow .`. Use `nix develop -c <command>` for a single unattended command.
2. Keep edits within your assigned paths. Coordinate shared wire changes and dependency updates with the integration owner. Commit resolved dependencies in the root `Cargo.lock`.
3. Write Client UI in NSH TSX under `apps/client`. Keep `apps/host` headless and `crates/protocol` limited to Rust wire types and constants. [Architecture overview](docs/architecture/overview.md)

## Product decisions and reference docs

- Product scope and vocabulary live in [PRODUCT.md](.agents/references/PRODUCT.md), [GLOSSARY.md](.agents/references/GLOSSARY.md), and the [product model](docs/architecture/product-model.md). Reference docs live under `.agents/references/`; read and update GLOSSARY.md there instead of creating a root copy.
- For visible UI changes, read [DESIGN.md](.agents/references/DESIGN.md) and verify in the native Client.
- For HTTP changes and compatibility, read the [protocol contract](docs/architecture/protocol.md). For persistence and archive policy, see [Host data](docs/architecture/data.md).
- Use branch `old` for Electron behavior and archived source references. The `old` branch worktree lives at `/home/eekrain/CODE/sakti-code-old` (relative to this checkout: `../sakti-code-old`).

## Verify changes

Use Forge in the default Nix shell for local Rust builds and tests. Add `-p <package>` to focus a run. Report the commands and results you ran. [Build and test guide](docs/development.md#build-and-test)

```sh
forge fmt --all -- --check
forge test --fast --locked --workspace
nix develop .#cargo -c cargo-clippy clippy --locked --workspace --all-targets -- -D warnings
forge build --locked -p sakti-host
SAKTI_SMOKE_HOST_BIN="$PWD/target/debug/sakti-host" scripts/smoke-host.sh
```

For Client changes, run the checks from the repository root inside the pinned Nix shell, with NSH 0.10.0 on that shell's `PATH`. Verify `nsh --version` there first.

```sh
nix develop -c nsh check apps/client
nix develop -c nsh test apps/client
```

Run test commands directly so their output and exit codes reach the tool. If output needs truncation through a shell pipeline, enable `pipefail`. With a local native extension, the first `nsh test` builds a separate Rust test runner and can take several minutes before TSX tests appear. Check for an active build before retrying. [Client setup](docs/development.md#client-setup) · the `nsh` skill's `references/mixed.md`

Host emits newline-delimited JSON on stderr. Read the startup address with `jq -c 'select(.fields.event == "host_started")' host.ndjson`. See the [development guide](docs/development.md) for capture and filtering, native launch checks, and Forge cache verification.
