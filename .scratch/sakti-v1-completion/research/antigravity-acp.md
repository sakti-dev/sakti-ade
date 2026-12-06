# Antigravity (`agy acp`) Research Findings

Verified directly against primary sources in `/tmp/orca` and live execution of `/home/eekrain/.nix-profile/bin/agy` (`1.5.22`).

## 1. Local Binary & Live `initialize` Output (`agy 1.5.22`)

- **Binary**: `/home/eekrain/.nix-profile/bin/agy` (`1.5.22`, `/nix/store/299zvx28sd3f4f5bvkycwsc3snbzfwz0-antigravity-cli-1.5.22/bin/agy`).
- **Command & transport**: `agy acp` defaults to `--stdio`. Other flags include `--process-per-session`, `--worker`, `--gemini-dir` (default `.gemini`), `--app-data-dir` (default `antigravity-cli`), `--add-dir`, `--agent`, `--disable-telemetry`, `--sandbox`, `--dangerously-skip-permissions`, `--login`.
- **Observed `initialize` response (`protocolVersion: 1`)**:
  - `agentInfo`: `{ name: "Antigravity ACP Server", version: "1.5.22" }`.
  - `agentCapabilities`:
    - `loadSession: true`
    - `sessionCapabilities`: `{ resume: {}, close: {}, load: {}, list: {}, additionalDirectories: {} }`
    - `promptCapabilities`: `{ image: true, audio: false, embeddedContext: true }`
    - `auth`: `{ logout: {} }`
    - `_meta.antigravity`: `{ tier: true, systemPrompt: { append: true } }`
    - **Important**: `mcpCapabilities` is omitted in `1.5.22` (unlike Orca's older `antigravity-v1.4.3-options.json` fixture).
  - `authMethods`: `oauth-personal`, `oauth-business`, `gemini-api-key`, `agent-platform`.
  - **Stderr side-effect**: Attempts to create `<home>/<app-data-dir>/log` on startup and warns on stderr if unwritable, while still serving stdio JSON-RPC.

## 2. Orca Launch, Home Isolation & Env Sanitization

- **Launch spec** (`/tmp/orca/src/main/antigravity/antigravity-acp-launch-spec.ts`):
  - Requires `Antigravity ACP Server >= 1.5.5`, `loadSession`, `sessionCapabilities.resume`, `sessionCapabilities.list`, and `_meta.antigravity.systemPrompt.append` (`antigravity-host-acp.ts:38-53`).
  - Spawns `agy acp` (with `--dangerously-skip-permissions` only when full-access is enabled without shared pooling).
  - Allowlists user CLI flags (`--add-dir`, `--agent`, `--log-file`, `--sandbox`, `--disable-telemetry`), because unknown flags cause `agy acp` to exit (`antigravity-cli-settings.ts`).
  - Sets `AGY_CLI_DISABLE_AUTO_UPDATE=true`.
- **Home & Env Sanitization** (`antigravity-acp-environment-sanitizer.ts`, `antigravity-agy-orca-home.ts`):
  - `oauth-personal` uses host home (`~/.gemini`); custom auth (`oauth-business`, `gemini-api-key`, `agent-platform`) can isolate via `--gemini-dir <home> --app-data-dir antigravity-acp` with `<home>/antigravity-acp/settings.json`.
  - Strips Crashpad pipe vars plus `GEMINI_API_KEY`, `GCLOUD_PROJECT`, `CLOUDSDK_CORE_PROJECT`, `GOOGLE_*`, `AGY_ACP_*` unless allowlisted for the chosen auth method.
  - Ephemeral probes use a disposable home without copying `agy`'s conversation store so startup crash recovery doesn't lock/mutate live sessions (`agy-discovery-home.ts`).
  - Calls ACP `authenticate` with `{ methodId }` *before* `session/new`/`session/resume` when overriding auth (`setupAcpSession`).

## 3. MCP Delivery & Wrapping

- Orca does **not** gate `mcpServers` on `agentCapabilities.mcpCapabilities` (`acpLaunchServers`).
- In `wrapAntigravityAcpMcpServers` (`/tmp/orca/src/main/antigravity/antigravity-acp-mcp-servers.ts:49-93`):
  - **HTTP/SSE MCP servers are passed through untouched**.
  - **Stdio MCP servers** are wrapped via `<cli> mcp stdio-bridge` with `ORCA_MCP_STDIO_TARGET` env JSON so CLI shims don't strip `NODE_OPTIONS`/`BUN_OPTIONS` or mangle arguments.
  - *Open check for implementation*: Verify live whether `agy acp 1.5.22` connects directly to `@sakti-code/server`'s HTTP `/mcp` server cleanly or needs a thin stdio bridge.

## 4. `session/resume`, `session/load`, `sessionMeta` & Errors

- Orca sets `resumePreference: 'resume'` (`session/resume` instead of `session/load` when supported, avoiding replaying full history).
- Standing instructions use `_meta: { antigravity: { systemPrompt: { append: text } } }` on `session/new` (`acp-instructions.ts:101-127`).
- Error/loss quirks (`/tmp/orca/src/main/acp/acp-dialects/antigravity-dialect.ts`):
  - Detects session loss (`Session not found`, `Failed to rebuild agent`, `failed to construct executor: plan model not specified`, `MODEL_PLACEHOLDER_*`, `Corrupted thought signature`) including reply-text notices.
  - Maps `Unknown model ID: <model>` as stale model error so idle processes can recycle cleanly.

## 5. `configOptions`, Permission Modes & Elicitation

- **Models & Thought Level** (`antigravity-model-families.ts`):
  - Built-in `<family>-<level>` models map onto `thought_level`/`thinking_level` config options; custom gateway `:<level>` models expose flat entries without separate `thought_level` and resolve variants onto `model`.
  - Rejects `MODEL_PLACEHOLDER_*` enums.
- **Permission modes**: Maps `{ ask: 'default', 'accept-edits': 'accept-edits', auto: 'auto', 'full-access': 'default' }` (with `--dangerously-skip-permissions` + full-access request answering for any prompts still emitted).
- **Elicitation**: Sending `clientCapabilities: { elicitation: { form: {} } }` enables `elicitation/create` form questionnaires (`ask_question` with free-text fields); without it, `agy` falls back to `session/request_permission` with `toolCallId` starting with `interaction_` (never auto-approved). Surfaces `_meta['agy.security.warning']` on permissions.

## 6. Tool Calls & Subagent Updates

- `normalizeToolUpdate` (`antigravity-dialect.ts:119-158`) normalizes Antigravity keys:
  - Input: `CommandLine`/`command_line`/`commandLine` -> `command`; `Cwd`/`WorkingDirectory`/`working_dir`/`workingDir`/`cwd` -> `cwd`.
  - Output: `combinedOutput`/`combined_output` -> `stdout`; `exitCode`/`exit_code` -> `exitCode`.
- `toolName` uses `'execute'` when `kind === 'execute'`.
- Handles `antigravity/session/child_update` notifications for subagent status/updates (`antigravity-child-sessions.ts`).
