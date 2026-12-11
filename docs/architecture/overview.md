# Architecture overview

The scaffold runs a Linux native Client and a standalone Host. Each process has its own launch and shutdown. The Client checks the Host when it opens and when the user selects **Check again**. Closing the Client leaves the Host running.

| Workspace member | Responsibility |
| --- | --- |
| `apps/client` | Native Shell Rust root, GTK launcher, and Host status view |
| `apps/host` | Headless process, loopback HTTP listener, and structured startup logs |
| `crates/protocol` | Shared response types and constants, independent of HTTP server and UI frameworks |

The build dependency direction is `Client → protocol ← Host`. Native Shell and GTK belong to the Client. Host and protocol build independently of UI toolkits. See the [protocol contract](protocol.md) for the current HTTP exchange.

## Planned runtime

The Host will own durable product state and schedule work. It can execute a Mission on its own machine. A separate Runner on another repository machine will execute assigned harness turns, Git worktree operations, builds, and tests, reporting progress and results to the Host.

```mermaid
flowchart LR
    Client["Client · desktop or Android"] --> Host["Host · state, scheduler, local execution"]
    Runner["Runner · execution on another machine"] --> Host
```

The Runner connection and Android use of the same Host require a future authenticated transport. The shared Native Shell Rust root gives Android the same Client code for protocol and product state while allowing platform-specific navigation. A future desktop tray can reopen the Client, show connection status, and offer an explicit action to stop a local Host.

See the [process decision](../adr/0007-rust-client-host-and-runner.md), [product model](product-model.md), and [data design](data.md).
