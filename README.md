# Sakti Code

Sakti Code is a native coding-agent workspace. The Rust scaffold pairs a Linux Client with a separately launched Host and checks their connection over loopback. The product direction includes a global Plan, Missions that span Projects, and execution on additional machines. [Product direction](PRODUCT.md)

## Quick start

From the repository root, enter the development shell with `nix develop`. If you use direnv, run `direnv allow .` in a trusted checkout to load the same shell automatically. The `nix develop .#cargo` shell provides plain Cargo and GTK. [Environment setup](docs/development.md#development-environment)

In one terminal, start Host.

```sh
cargo run --locked -p sakti-host
```

In a second terminal in the development shell, open Client from a Linux graphical session.

```sh
cargo run --locked -p sakti-client
```

The window shows **Host connected**. If you open Client first, start Host and select **Check again**. Closing Client leaves Host running. Stop Host with Ctrl+C in its terminal.

## Workspace

| Path | Responsibility |
| --- | --- |
| [apps/client](apps/client) | Native Shell Client and Linux launcher |
| [apps/host](apps/host) | Headless Host process and health route |
| [crates/protocol](crates/protocol) | Shared wire types and constants |

- Build, test, and inspect logs. [Development guide](docs/development.md)
- Read the process and dependency boundaries. [Architecture overview](docs/architecture/overview.md)
- Understand the Plan and Mission workflow. [Product model](docs/architecture/product-model.md)
- Review the interface direction and domain terms. [Design](DESIGN.md) · [Glossary](GLOSSARY.md)
- Consult the previous Electron implementation in branch `old`.
