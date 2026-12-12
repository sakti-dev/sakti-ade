# Sakti Code agent instructions

## Implementation requires an explicit command

Start coding only when the user explicitly asks for implementation. Keep questions, roadmap discussions, and planning requests within investigation and documentation. Wait for an explicit implementation command before editing source, tests, or build configuration, or delegating those changes to another agent.

## Project skills

Do not load, invoke, recommend, or require Superpowers skills for Sakti work. This applies to the `superpowers:` namespace and copies of those skills installed without the namespace.

Prefer Matt Pocock's skills when they fit the task. Use `grill-with-docs`, when available, to clarify product or architecture decisions against Sakti's glossary, product model, and ADRs. Follow the project-specific Rust, NSH, and Dot workflows for their respective tasks.

Follow [COMMITS.md](COMMITS.md) after integrating a Dot implementation.

## Pi delegation

Include this instruction in every task brief delegated to Pi: “You are running in Pi with Code Mode enabled. Use the Code Mode interface provided by your session to discover and call tools.” Put it directly in the brief so it reaches the agent even when the parent conversation is unavailable.

For tasks that run commands, include a working Code Mode example: `return await tools.bash({ command: "git status --short" });`. The `bash` tool takes `command`. Include the checkout path and the applicable verification commands in the brief. Have Pi report each command's actual exit code.

## First milestone after the scaffold

Deliver one local **Plan** turn end to end. Begin by drafting the Client–Host contract for submitting a message, observing the turn, and reloading the conversation. Agree on that contract before dividing implementation work between the NSH Client and the Rust Host. The Host should run one real Vibe ACP turn and persist the conversation in an isolated local data directory. Project registration, Missions, remote Runner, and Android are later milestones. [Scaffold roadmap](docs/superpowers/plans/2026-12-11-rust-scaffold.md#next-work-after-scaffold)

Acceptance starts with zero registered Projects. Send a message from Plan, close and reopen the Client during the turn, and confirm the same conversation shows the completed reply. Restart the Host and verify that the conversation and reply are still available.

## Work in the workspace

1. Load the pinned environment with `nix develop` or approve the trusted worktree with `direnv allow .`. Use `nix develop -c <command>` for a single unattended command.
2. Keep edits within your assigned paths. Coordinate shared wire changes and dependency updates with the integration owner. Commit resolved dependencies in the root `Cargo.lock`.
3. Write Client UI in NSH TSX under `apps/client`. Keep `apps/host` headless and `crates/protocol` limited to Rust wire types and constants. [Architecture overview](docs/architecture/overview.md)

## Find code and product decisions

- Code discovery uses codebase-memory MCP when available. Index the checkout first if needed, then use `search_graph` for symbols, `trace_path` for call chains, and `get_code_snippet` for definitions. With codedb, start with `codedb_context` in local mode, then use `codedb_explain` for a definition and its callers. Use file search for literals and when the indexes lack the relevant source.
- Product scope and vocabulary live in [PRODUCT.md](PRODUCT.md), [GLOSSARY.md](GLOSSARY.md), and the [product model](docs/architecture/product-model.md).
- NSH Client changes use the vendored [nsh skill](.agents/skills/nsh/SKILL.md). For visible UI changes, read the [NSH design guides](.agents/skills/nsh-design-guides/SKILL.md) and [DESIGN.md](DESIGN.md), then verify in the native Client.
- For HTTP changes and compatibility, read the [protocol contract](docs/architecture/protocol.md). For persistence and archive policy, see [Host data](docs/architecture/data.md).
- Use branch `old` for Electron behavior and archived source references. The `old` branch worktree lives at `/home/eekrain/CODE/sakti-code-old` (relative to this checkout: `../sakti-code-old`).

## Verify changes

For the Rust workspace, use `forge build --locked -p <package>` and `forge test --fast --locked -p <package>` for local iteration. Report the commands and results you ran. Run these integrated checks in `nix develop .#cargo`, or unset `CARGO` in the default shell before running them. The default shell directs NSH's internal Cargo calls to Forge.

```sh
cargo-fmt fmt --all -- --check
cargo-clippy clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
scripts/smoke-host.sh
```

For Client changes, run the checks from the repository root inside the pinned Nix shell, with NSH 0.9.0 on that shell's `PATH`. Verify `nsh --version` there first.

```sh
nix develop -c nsh check apps/client
nix develop -c nsh test apps/client
```

Run test commands directly so their output and exit codes reach the tool. If output needs truncation through a shell pipeline, enable `pipefail`. With a local native extension, the first `nsh test` builds a separate Rust test runner and can take several minutes before TSX tests appear. Check for an active build before retrying. [Client setup](docs/development.md#client-setup) · [NSH mixed app workflow](.agents/skills/nsh/references/mixed.md)

Host emits newline-delimited JSON on stderr. Read the startup address with `jq -c 'select(.fields.event == "host_started")' host.ndjson`. See the [development guide](docs/development.md) for capture and filtering, native launch checks, and Forge cache verification.
