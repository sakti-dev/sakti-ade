# Architecture overview

The scaffold runs a Linux native Client and a standalone Host. Each process has its own launch and shutdown. The Client checks the Host when it opens and when the user selects **Check again**. Closing the Client leaves the Host running.

| Path | Responsibility |
| --- | --- |
| `apps/client` | Native Shell TSX entry, Host status view, and Client tests |
| `apps/host` | Headless process, loopback HTTP listener, and structured startup logs |
| `crates/protocol` | Shared response types and constants, independent of HTTP server and UI frameworks |

The Rust Host imports `crates/protocol`. The TSX Client uses the same HTTP contract through NSH networking. Native Shell renders the Client with QuickJS and GTK on Linux. Host and protocol build independently of UI toolkits. See the [protocol contract](protocol.md) for the current HTTP exchange.

## Host source layout

Paths are relative to `apps/host/src/`.

| Path | Responsibility |
| --- | --- |
| `plan/`, `projects/`, `http.rs` | Global Plan and Exploration, Project registration, and their HTTP routes. Plan does not require a Mission or even a registered Project. |
| `missions/` | Approval, Specify, Build, Work Slice scheduling, result integration, Verify, diffs, and reviewed merge. `lifecycle/` owns cross-phase status and explicit resume; `contract/` holds the handoff types. These modules decide what may happen to a Mission. |
| `workers/`, `worker_execution/` | `workers/` owns attempt views, chat persistence, and advisory recovery. `worker_execution/` owns the run and dispatch journal, gates dispatch and native resume, and wires in the provider adapters. |
| `harnesses/providers/` | Pi, Codex, Vibe, and Antigravity own their launch configuration, provider protocols, resume handling, and extensions. Each provider keeps its focused tests and fixtures nearby. |
| `harnesses/`, `worker_credentials/` | Shared provider catalog, installation, turn inputs and results, ACP transport, process supervision, and Worker credential settings. |
| `projects/git.rs`, Mission `git.rs` modules | Git operations and checks, from Project lookup to Mission worktrees, integration, Verify, and merge. The owning workflow decides when to call them. |
| `db/` | Apply the two startup migration phases, embed the ordered SQL in `apps/host/sql/migrations/`, and configure each SQLite handle. Stores retain their runtime queries. |
| `main.rs`, `services.rs` | Start and stop the locked Host, assemble ports, enforce the recovery/audit barriers, and mount the routers. |

Internal contract suites and their fixtures live with their owners; the existing Cargo test targets load them from `apps/host/tests/`. Tests that launch the real `sakti-host` binary, including `single_project_mission_lifecycle`, remain integration targets.

See [Host data](data.md#sqlite-startup) for the migration order, compatibility rules, and historical fixtures.

## Planned runtime

The Host will own durable product state and schedule work. It can execute a Mission on its own machine. A separate Runner on another repository machine will execute assigned harness turns, Git worktree operations, builds, and tests, reporting progress and results to the Host.

```mermaid
flowchart LR
    Client["Client · desktop or Android"] --> Host["Host · state, scheduler, local execution"]
    Runner["Runner · execution on another machine"] --> Host
```

The Runner connection and Android use of the same Host require a future authenticated transport. The shared Native Shell TSX entry gives Android the same Client code for protocol and product state while allowing platform-specific navigation. A future desktop tray can reopen the Client, show connection status, and offer an explicit action to stop a local Host.

See the [process decision](../adr/0007-rust-client-host-and-runner.md), [product model](product-model.md), and [data design](data.md).
