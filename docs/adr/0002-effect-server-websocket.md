# 0002: Supervised In-Process Effect v4 Server with WebSocket Streaming

- **Status**: Accepted
- **Date**: 2026-12-04

## Context

Sakti Code must run multiple **Harnesses** in parallel across different **Missions** (each as an ACP stdio JSON-RPC subprocess), stream real-time updates to the SolidJS renderer, and remain resilient to buggy harness processes or unexpected errors.

We needed to decide how the Electron Main process, ACP subprocesses, and SolidJS renderer communicate and isolate failures.

## Decision

1. **In-process Effect v4 server in Electron Main**: Run an Effect v4 HTTP + WebSocket server inside Electron Main on `127.0.0.1:<ephemeral-port>`, passing connection details to the renderer via preload.
2. **Fiber supervision & self-healing**: Use Effect supervision so individual harness subprocesses or request fibers can fail and restart independently without crashing the server or other active Missions.
3. **WebSocket streaming**: Stream ACP events, turn updates, and cross-workspace permission requests from the Effect server to the SolidJS renderer over WebSocket.
4. **Lazy-spawn & cross-workspace permissions**:
   - Subprocesses are lazy-spawned on demand (when sending a message or clicking **Resume** / **Resume All**) and torn down when a Mission is **Archived**.
   - Pending `session/request_permission` requests are held/persisted on the server and surfaced in a non-blocking **top-right** floating queue across all Workspaces so background Missions never silently stall.

## Consequences

- **Pros**:
  - Clean decoupling between UI (SolidJS) and agent runtime (Effect + ACP) without orphan child-process cleanup issues.
  - Parallel Mission execution with isolated failure domains.
  - Non-blocking UX for background Mission approvals and recovery.
- **Cons**:
  - Adds Effect v4 server/WebSocket boilerplate compared to direct Electron `ipcMain`/`ipcRenderer` calls.
