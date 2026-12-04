# E2E Integration & Visual Verification Spec

## Goal

Wire the completed ACP runtime pieces (`session-store`, `MessageTimeline`, `ws-client`, `vibe-acp-adapter`, and `TopRightQueues`) into the live Electron desktop app and verify the full end-to-end flow visually.

## Scope

1. **ChatView Integration**: Replace the placeholder thread list in `ChatView` with `MessageTimeline` backed by `activeSessionStore`, and bind composer drafts to `getDraft`/`setDraft`.
2. **Renderer Bootstrap**: Connect `createWsClient` + `connectChatRuntime` on renderer startup using the Effect server port/token exposed by Electron preload, and wire `TopRightQueues` `onPermissionReply` to `wsClient.send`.
3. **Visual & E2E Verification**: Launch the Electron app, run a live prompt through `vibe-acp` + SQLite, and verify UI rendering, streaming stability, and workspace switching via `orca-computer-use`.
