# Sakti Code

Sakti Code is a native coding-agent workspace. The scaffold pairs a Native Shell TSX Client with a separately launched Rust Host and checks their connection over loopback. The product direction includes a global Plan, Missions that span Projects, and execution on additional machines. [Product direction](PRODUCT.md)

## Quick start

From the repository root, enter the development shell with `nix develop`. If you use direnv, run `direnv allow .` in a trusted checkout to load the same shell automatically. The `nix develop .#cargo` shell is available for Host-only development. [Environment setup](docs/development.md#development-environment)

In one terminal, start Host.

```sh
cargo run --locked -p sakti-host
```

Install the NSH 0.9.0 CLI, then open Client from a Linux graphical session. [Client setup](docs/development.md#client-setup)

```sh
nsh run apps/client --target linux
```

The window shows **Host connected**. If you open Client first, start Host and select **Check again**. Closing Client leaves Host running. Stop Host with Ctrl+C in its terminal.

## Workspace

| Path | Responsibility |
| --- | --- |
| [apps/client](apps/client) | Native Shell TSX entry and Client tests |
| [apps/host](apps/host) | Headless Host process and health route |
| [crates/protocol](crates/protocol) | Rust wire types and contract tests |

- Build, test, and inspect logs. [Development guide](docs/development.md)
- Read the process and dependency boundaries. [Architecture overview](docs/architecture/overview.md)
- Understand the Plan and Mission workflow. [Product model](docs/architecture/product-model.md)
- Review the interface direction and domain terms. [Design](DESIGN.md) · [Glossary](GLOSSARY.md)
- Consult the previous Electron implementation in branch `old`.
