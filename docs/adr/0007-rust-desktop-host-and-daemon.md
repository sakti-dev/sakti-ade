# 0007: Rust desktop, host, and daemon

- **Status**: Proposed
- **Date**: 2026-12-11

Sakti will have a native Rust desktop client and a standalone Rust host. The host owns the runtime and persistent Mission state. Closing the desktop window leaves the host and active work running. The desktop can reconnect to a local or remote host and load the current state. The host can execute work locally, while a remote daemon runs harnesses, Git worktree operations, builds, and tests on the machine that holds the repository. These processes carry the [global Plan and Mission model](0006-global-plan-and-project-missions.md).

## Desktop controls

The desktop can offer a tray menu for reopening its window, inspecting connection status, and explicitly stopping a local host. The host and daemon can run headless. On Linux, tray visibility depends on the desktop environment. [Native Shell desktop API](https://nsh.dev/modules/nsh-desktop/)

## First remote validation

Use one native desktop client, one standalone host, and one registered repository on a remote daemon. Run a harness turn, create a Mission worktree, run its checks, and reconnect the client to the active Mission. Then validate a Mission whose repositories run on different machines.

## Fresh start for Rust data

The first Rust release starts with a fresh data directory. The existing Electron data is kept separately as an archive. Users can register their existing repositories with the Rust host, which implements the product model from ADR-0006.
