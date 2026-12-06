---
id: 01-antigravity-acp-dialect-research
label: wayfinder:research
status: closed
blocked_by: []
---

# Antigravity (`agy acp`) Dialect, Auth, & Capabilities

## Question

How does Orca (`/tmp/orca/src/main/antigravity/` and `/tmp/orca/src/main/acp/acp-dialects/antigravity-dialect.ts`) launch `agy acp`, sanitize env/auth/accounts, handle MCP servers (HTTP vs stdio bridge), handle `session/load`, `configOptions`, `elicitation`, and tool calls — and what capabilities does the local `agy` binary expose?

## Resolution

Captured in [research/antigravity-acp.md](../research/antigravity-acp.md) from `/tmp/orca` primary sources and live execution of `/home/eekrain/.nix-profile/bin/agy` (`1.5.22`):

- `agy acp` `1.5.22` is installed locally, advertises `loadSession: true`, `sessionCapabilities.resume`/`list`/`load`, `_meta.antigravity.systemPrompt.append: true`, and `authMethods` (`oauth-personal`, `oauth-business`, `gemini-api-key`, `agent-platform`), while omitting `mcpCapabilities` from `initialize`.
- Orca leaves HTTP MCP servers unwrapped (`antigravity-acp-mcp-servers.ts`), sanitizes Google/Gemini env keys (`antigravity-acp-environment-sanitizer.ts`), uses `resumePreference: 'resume'` (`session/resume`), normalizes `CommandLine`/`Cwd`/`combinedOutput`/`exitCode` tool payloads, handles `elicitation/create` + `interaction_*` fallback questions, and checks `Unknown model ID` / `MODEL_PLACEHOLDER_*` / corrupted thought-signature errors.

