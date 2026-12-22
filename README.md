# Sakti

Sakti is a native desktop workspace for planning, supervising, and reviewing coding-agent work across Git repositories. A local Rust Host runs agents and persists work. The Native Shell Client is where you talk to agents, approve plans, and review changes.

## How it works

1. **Plan with Captain.** Start a conversation, give it Project context, and turn a proposal into a Mission when you’re ready.
2. **Specify with the Mission Leader.** Agree on the approach and review the specification and its referenced files before approving Build.
3. **Follow implementation and verification.** Track Work Slices, open Worker conversations, and inspect changes across the Mission’s Projects. Review the result before merging.

## Install on Linux x86-64

The production package requires a graphical Linux session and Nix with flakes enabled. The first build compiles the Host and native Client from source.

```sh
nix profile add github:sakti-dev/sakti-ade#sakti
sakti
```

You can also launch the same package without adding it to a profile.

```sh
nix run github:sakti-dev/sakti-ade#sakti
```

The package provides a **Sakti** desktop entry and a standalone `sakti-host` command. The desktop launcher starts its own local Host on port 47735 and stops it when the window closes. Production data and logs live under `~/.sakti/`. [Data paths](docs/architecture/data.md#host-data-directory)

## Develop from a checkout

Install the NSH 0.10.0 CLI and run `./scripts/dev.sh` from the repository root. The script enters the pinned Nix shell, builds the Host with Forge, and opens the Client with hot reload. If NSH is outside your `PATH`, set `SAKTI_NSH` to its executable path. [Development setup](docs/development.md#development-environment)

| Command | What it runs |
| --- | --- |
| `./scripts/dev.sh` | Development Host and Client with separate local state |
| `./scripts/dev.sh --prod` | Development build and hot reload using your live `~/.sakti/` state |
| `./scripts/dev.sh --preview-release` | Interactive workspace with fixture data and temporary storage |
| `nix run .#sakti` | Production Host and Client built from the current checkout |

Close the installed app or stop any standalone Host before starting a local Host on the same port. In `--prod` mode, the Host appends to `~/.sakti/logs/host.ndjson` and NSH output is captured in `~/.sakti/logs/client/dev.log`. [Builds, tests, and logs](docs/development.md)

## Repository

| Path | Responsibility |
| --- | --- |
| [apps/client](apps/client) | Native Shell desktop Client and its tests |
| [apps/host](apps/host) | Rust Host, persistence, and agent execution |
| [crates/protocol](crates/protocol) | Shared wire types and contract tests |
| [nix](nix) | Linux release packaging and NSH build patches |

See the [architecture overview](docs/architecture/overview.md), [product model](docs/architecture/product-model.md), and [design guide](.agents/references/DESIGN.md). The previous Electron implementation is preserved in the local archive branch `old`.
