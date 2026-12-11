# Sakti Code agent instructions

## Work in the workspace

1. Load the pinned environment with `nix develop` or approve the trusted worktree with `direnv allow .`. Use `nix develop -c <command>` for a single unattended command.
2. Keep edits within your assigned paths. Coordinate shared wire changes and dependency updates with the integration owner. Commit resolved dependencies in the root `Cargo.lock`.
3. Write Client UI in NSH TSX under `apps/client`. Keep `apps/host` headless and `crates/protocol` limited to Rust wire types and constants. [Architecture overview](docs/architecture/overview.md)

## Find code and product decisions

- Code discovery uses codebase-memory MCP when available. Index the checkout first if needed, then use `search_graph` for symbols, `trace_path` for call chains, and `get_code_snippet` for definitions. With codedb, start with `codedb_context` in local mode, then use `codedb_explain` for a definition and its callers. Use file search for literals and when the indexes lack the relevant source.
- Product scope and vocabulary live in [PRODUCT.md](PRODUCT.md), [GLOSSARY.md](GLOSSARY.md), and the [product model](docs/architecture/product-model.md).
- NSH Client changes use the vendored [nsh skill](.agents/skills/nsh/SKILL.md). For visible UI changes, read the [NSH design guides](.agents/skills/nsh-design-guides/SKILL.md) and [DESIGN.md](DESIGN.md), then verify in the native Client.
- For HTTP changes and compatibility, read the [protocol contract](docs/architecture/protocol.md). For persistence and archive policy, see [Host data](docs/architecture/data.md).
- Use branch `old` for Electron behavior and archived source references.

## Verify changes

For the Rust workspace, use `forge build --locked -p <package>` and `forge test --fast --locked -p <package>` for local iteration. Report the commands and results you ran. Run these checks for the integrated workspace.

```sh
cargo-fmt fmt --all -- --check
cargo-clippy clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
scripts/smoke-host.sh
```

For Client changes, run `nsh check apps/client` and `nsh test apps/client` with NSH 0.9.0. [Client setup](docs/development.md#client-setup)

Host emits newline-delimited JSON on stderr. Read the startup address with `jq -c 'select(.fields.event == "host_started")' host.ndjson`. See the [development guide](docs/development.md) for capture and filtering, native launch checks, and Forge cache verification.
