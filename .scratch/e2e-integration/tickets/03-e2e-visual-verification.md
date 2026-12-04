---
id: 03-e2e-visual-verification
status: open
blocked_by:
  - 02-electron-runtime-bootstrap
spec: ../spec.md
---

# Live Electron E2E & Visual Verification

## Goal

Launch the Electron desktop app with the in-process Effect server and `vibe-acp` / mock harness, and verify the live UI using `orca-computer-use`.

## Acceptance Criteria

- Electron window boots cleanly with the 3-pane layout and connects to the Effect WS server.
- Sending a prompt streams deltas into `MessageTimeline` with zero layout regressions.
- Switching workspaces evicts previous turns and loads history cleanly.
