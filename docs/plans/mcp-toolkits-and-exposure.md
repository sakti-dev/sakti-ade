# MCP Toolkits, `McpServer.layerHttp`, & Deferred Exposure Plan

> **Goal:** Replace Sakti Code's hand-rolled `POST /mcp` JSON-RPC handler with Effect 4.2.0's `McpServer.layerHttp`, domain-organized `toolkits/`, unskippable `McpToolAccess` declarations, `McpToolExposure` (`deferred` via `notifications/tools/list_changed` + `deferred-proxy` for Antigravity), context-budget snapshot tests, and a stdio bridge (`AcpMcpStdioBridge`) for ACP harnesses that drop HTTP MCP servers.

---

## Current State vs. Target Architecture

### Current State (Sakti Code)
- [packages/server/src/mcp/tools.ts](../../packages/server/src/mcp/tools.ts): Flat catalog of 8 hand-written JSON Schema objects (`PLAN_TOOLS`, `MISSION_TOOLS`, `WORKER_TOOLS`).
- [packages/server/src/mcp/mcp-server.ts](../../packages/server/src/mcp/mcp-server.ts): ~590 lines of manual `ParseResult` validators, `switch (method)` JSON-RPC dispatch, and `listChanged: false`.
- [packages/server/src/server/chat-server.ts](../../packages/server/src/server/chat-server.ts): `POST`-only `/mcp` route (`405` on `GET`, so no SSE stream for server-to-client notifications).
- [packages/server/src/runtime.ts](../../packages/server/src/runtime.ts): `mcpServersFor` injects only `{ type: "http", name: "sakti", url, headers }`.

### Target State (Adapted from T3 Code for `effect@4.2.0`)
- **`effect/ai` `McpServer.layerHttp`** is the single `/mcp` source of truth (Streamable HTTP + SSE + session negotiation).
- **`packages/server/src/mcp/toolkits/<domain>/{tools.ts, handlers.ts}`** replaces flat `tools.ts` + manual parsers with `Tool.make` + `Toolkit.make` + Effect `Schema`.
- **`McpToolAccess`** makes access-class declaration (`reads`, `writesMission`, `writesWorker`, `writesPlan`, etc.) structurally unskippable via a private-constructor `Declaration` class.
- **`McpInvocationContext`** is an Effect service resolved per request in `McpServer.middleware` from `x-sakti-token` / `Bearer` + `x-sakti-workspace-id` (+ optional `x-sakti-mode-limit` ceiling).
- **`McpToolExposure`** supports `"full"` (current default for tiny role sets), `"deferred"` (`tool_search` + `notifications/tools/list_changed`), and `"deferred-proxy"` (`tool_search` + `tool_call` within an `8,000`-byte schema budget for Antigravity).
- **`AcpMcpStdioBridge`** relays stdio JSON-RPC verbatim to `/mcp` with a `sessionBarrier` for harnesses that don't support HTTP MCP servers.

---

## Effect `4.2.0` API Notes (Critical for Workers)

Sakti Code uses `effect@4.2.0` (verified in `packages/server/package.json`). Before editing, check exact types in:
- `packages/server/node_modules/effect/dist/ai/McpServer.d.ts`
- `packages/server/node_modules/effect/dist/ai/McpProtocol.d.ts`
- `packages/server/node_modules/effect/dist/ai/Tool.d.ts`
- `packages/server/node_modules/effect/dist/ai/Toolkit.d.ts`
- `packages/server/node_modules/effect/dist/http/HttpRouter.d.ts`

Key imports in `effect@4.2.0`:
```ts
import { McpProtocol, McpSchema, McpServer, Tool, Toolkit } from "effect/ai";
import { HttpRouter, HttpServerRequest, HttpServerResponse } from "effect/http";
```

---

## Slice 1: `McpInvocationContext`, `McpToolAccess`, & Domain `toolkits/`

**Scope:** Pure MCP domain modules + toolkits. Do **not** modify `chat-server.ts` or `runtime.ts` in this slice yet.

### Files to Create
1. `packages/server/src/mcp/mcp-invocation-context.ts`
   - Define `McpWorkspaceKind = "plan" | "mission" | "worker"` (re-export or import from `../mission/mission-service.ts`).
   - Define `McpInvocationContext` service tag (`Context.Service` / `ServiceMap.Service` matching `effect@4.2.0`):
     - `workspaceId: string`
     - `kind: McpWorkspaceKind`
     - `exposureMode: "full" | "deferred" | "deferred-proxy"`
     - `modeLimit?: "approval-required" | "auto-accept-edits" | "auto" | "full-access"`
   - Helper `resolveWorkspaceKind(kind: McpWorkspaceKind)` and `requireKind(allowed: readonly McpWorkspaceKind[])`.

2. `packages/server/src/mcp/mcp-tool-access.ts`
   - Private symbol `const builtHere = Symbol("McpToolAccess.builtHere")`.
   - `export class Declaration` with private constructor verifying `symbol === builtHere`, holding:
     - `allowedKinds: readonly McpWorkspaceKind[]`
     - `accessKind: "read" | "write"`
     - `runPrelude: Effect.Effect<McpInvocationContext, McpSchema.McpError>` (verifies `McpInvocationContext` exists and `ctx.kind` is in `allowedKinds`; otherwise fails with a clean MCP error).
   - Export intent builders:
     - `reads(kinds)`
     - `writesPlan()` (only `"plan"`)
     - `writesMission()` (only `"mission"`)
     - `writesWorker()` (only `"worker"`)
     - `either(...)`
   - Export `toToolkitLayer(toolkit, declarations, buildHandlers)` which binds each tool's handler through its `Declaration.runPrelude` before registering with `McpServer.registerToolkit` (or `Toolkit.toLayer`).

3. `packages/server/src/mcp/advertised-json-schema.ts`
   - Compact JSON Schema transformer for LLM function declarations (flatten tagged unions, drop `null` branches, strip non-string enums for Gemini/Antigravity compatibility).

4. Domain toolkits under `packages/server/src/mcp/toolkits/`:
   - `plan/tools.ts` & `plan/handlers.ts`:
     - `create_mission` (`writesPlan`)
     - `list_missions` (`reads(["plan"])`)
     - `get_mission` (`reads(["plan"])`)
   - `mission/tools.ts` & `mission/handlers.ts`:
     - `transition_mission` (`writesMission`)
     - `message_worker` (`writesMission`)
     - `manage_task` (`writesMission`)
   - `worker/tools.ts` & `worker/handlers.ts`:
     - `message_leader` (`writesWorker`)
     - `complete_task` (`writesWorker`)
   - Each `tools.ts` defines tools with `Tool.make(name, { description, parameters: Schema.Struct(...), success: Schema.Unknown })` and `Toolkit.make(...)`.
   - Reuse `MissionToolExecutor` from `../mission/mission-service.ts` so `ChatHub` doesn't need signature changes in Slice 1.

### Acceptance Criteria (Slice 1)
- Unit tests in `packages/server/src/mcp/__tests__/mcp-tool-access.test.ts` verify:
  - Calling a `mission` tool from a `worker` or `plan` `McpInvocationContext` is rejected before reaching `MissionToolExecutor`.
  - All 8 tools validate parameters via Effect `Schema` (invalid `tasks`/`edges`/missing `name` fail with structured invalid-params errors).
- `pnpm --filter @sakti-code/server typecheck` passes.

---

## Slice 2: `McpServer.layerHttp` + `chat-server.ts` Integration

**Scope:** Replace hand-rolled JSON-RPC handling in `mcp-server.ts` and `chat-server.ts` with `McpServer.layerHttp`.

### Files to Create / Modify
1. `packages/server/src/mcp/mcp-http-server.ts` (new):
   - Auth + scoping `McpServer.middleware<{ provides: McpInvocationContext }>()`:
     - Reads `x-sakti-token` or `Authorization: Bearer <token>` (rejects with `-32001` / `401` on mismatch).
     - Reads `x-sakti-workspace-id`, resolves `HistoryStore.getWorkspaceLocation(workspaceId)` and `mcpWorkspaceKindFor(location.kind)`.
     - Reads optional `x-sakti-tool-exposure` (`"full" | "deferred" | "deferred-proxy"`, default `"full"` initially, switching to `"deferred"`/`"deferred-proxy"` in Slice 3).
     - Provides `McpInvocationContext` to downstream handlers and visibility checks.
   - `McpServer.visibility` per toolkit (`planVisibility`, `missionVisibility`, `workerVisibility`) so `tools/list` returns only tools matching `ctx.kind`.
   - `layerSaktiMcpHttp({ token, path: "/mcp" })` built with `McpServer.layerHttp({ name: "sakti", version: "0.1.0", path: "/mcp", protocols: ..., allowSessionTermination: true, registrations })`.
   - Export `layerInProcessMcpServer` (or `handleMcpMessage` shim if unit tests call it directly, backed by `McpServer.McpServer.layer` rather than hand-rolled parsing).

2. `packages/server/src/server/chat-server.ts` & `packages/server/src/runtime.ts`:
   - Compose `HttpRouter` (where `McpServer.layerHttp` registers `/mcp` `GET`, `POST`, `DELETE`) with `handleHttpRequest` so `/mcp` goes through `McpServer.layerHttp` while all existing REST + `/ws` routes remain untouched.
   - Ensure CORS headers (`Access-Control-Allow-Origin: *`, `Access-Control-Allow-Headers` including `x-sakti-token`, `x-sakti-workspace-id`, `x-sakti-tool-exposure`, `mcp-session-id`, `mcp-protocol-version`) are preserved.

3. Update/remove obsolete parts of `packages/server/src/mcp/mcp-server.ts` and `packages/server/src/mcp/tools.ts` (keep re-exports only if external tests import `MCP_PROTOCOL_VERSION`, etc.).

### Acceptance Criteria (Slice 2)
- `packages/server/src/mcp/__tests__/mcp-tools.test.ts` passes against the new toolkit handlers.
- `packages/server/src/__tests__/plan-mcp-missions.e2e.test.ts` passes unchanged over real HTTP `/mcp` (including `initialize`, `tools/list`, `tools/call`, role rejection, and `401`/`400` auth/workspace checks).
- `GET /mcp` SSE stream connects cleanly with valid headers.

---

## Slice 3: `McpToolExposure` (`deferred` + `deferred-proxy`) & Context Budget Guard

**Scope:** Dynamic tool discovery + Antigravity 8 KB proxy budget + CI context-budget test.

### Files to Create / Modify
1. `packages/server/src/mcp/mcp-tool-exposure.ts`
   - `DIRECT_TOOLS`: core tools always visible for the session's `kind` + `"tool_search"`.
   - `PROXY_DIRECT_TOOLS`: `DIRECT_TOOLS` + `"tool_call"`.
   - `MAX_PROXY_SCHEMA_BYTES = 8_000` (fits comfortably under Antigravity's ~10 KB inline MCP result cap).
   - `MAX_SESSIONS = 256` bounded LRU tracking unlocked tools per `sessionId`.
   - `search(sessionId, query, { mode, allowedTools })`:
     - Tokenizes `query`, scores enabled tools for the caller's `McpWorkspaceKind` (name exact match `100`, name substring `3`, description substring `1`), caps at `MAX_RESULTS = 10`.
     - In `"deferred"` mode: adds matches to session LRU, calls `announceListChanged()` (`server.notifications["notifications/tools/list_changed"]({})`), returns `{ name, description }`.
     - In `"deferred-proxy"` mode: packs `{ name, description, inputSchema }` within `8_000` bytes (degrading `withSchema` → `compact` without schema → truncated description if needed); does **not** emit `list_changed`.
   - `isListed(sessionId, toolName, mode)`.

2. `packages/server/src/mcp/toolkits/tool-search/tools.ts` & `handlers.ts`
   - `tool_search` (`query: Schema.String`).
   - `tool_call` (`name: Schema.String`, `arguments: Schema.Record(Schema.String, Schema.Unknown)`), forwarding to the target toolkit handler through `McpToolAccess` (so `deferred-proxy` never bypasses role/access checks!).

3. `packages/server/src/mcp/__tests__/agent-context-budget.test.ts` & `agent-context-budget.json`
   - Snapshots exact UTF-8 byte sizes of `tools/list` output for each `McpWorkspaceKind` × exposure mode (`full`, `deferred`, `deferred-proxy`).
   - Fails CI if any byte budget increases without explicitly updating `agent-context-budget.json`.

### Acceptance Criteria (Slice 3)
- Unit + HTTP `/mcp` integration tests verify:
  - `deferred` mode lists only core + `tool_search` initially, emits `notifications/tools/list_changed` on `tool_search`, and unlocks matched tools on subsequent `tools/list`.
  - `deferred-proxy` mode keeps `tools/list` fixed (+ `tool_call`), stays `<= 8_000` bytes on `tool_search`, and executes unlocked tools via `tool_call` with full `McpToolAccess` enforcement.
  - `agent-context-budget.test.ts` passes.

---

## Slice 4: `AcpMcpStdioBridge` & Multi-Transport Harness Injection

**Scope:** Let Sakti inject `/mcp` into harnesses that only speak stdio MCP (or drop HTTP MCP servers), without reimplementing tools.

### Files to Create / Modify
1. `packages/server/src/mcp/acp-mcp-stdio-bridge.ts`
   - Reads `SAKTI_MCP_ENDPOINT`, `SAKTI_MCP_TOKEN`, `SAKTI_MCP_WORKSPACE_ID`, and optional `SAKTI_MCP_TOOL_EXPOSURE` from `process.env`.
   - Relays newline-delimited JSON-RPC from `process.stdin` to `POST <endpoint>` (and opens `GET <endpoint>` SSE stream if `Accept: text/event-stream` notifications are needed) and writes JSON-RPC responses/notifications verbatim to `process.stdout`.
   - **Hardening rules (from T3 Code's `AcpMcpStdioBridge.ts`):**
     - **Verbatim relay**: never schema-decode or strip unknown fields from JSON-RPC payloads.
     - **`sessionBarrier`**: serialize incoming lines until `initialize` completes and `mcp-session-id` / `mcp-protocol-version` headers are captured.
     - **Line framing**: handle `U+2028` / `U+2029` safely without splitting JSON lines prematurely.

2. `packages/server/src/runtime.ts` & `packages/server/src/harness/`
   - Expose a per-harness capability flag (e.g. `mcpTransport: "http" | "stdio"`) in harness profiles/presets.
   - `mcpServersFor(workspaceId, harnessId)`:
     - When `"http"` (e.g. `vibe-acp`, `antigravity`): emit `{ type: "http", name: "sakti", url, headers }` (plus `x-sakti-tool-exposure` per harness capability).
     - When `"stdio"`: emit `{ type: "stdio", name: "sakti", command: process.execPath, args: [bridgeEntrypoint], env: { SAKTI_MCP_ENDPOINT, SAKTI_MCP_TOKEN, SAKTI_MCP_WORKSPACE_ID, ... } }`.

### Acceptance Criteria (Slice 4)
- Integration test spawns `acp-mcp-stdio-bridge` as a child process against a live Sakti `McpServer.layerHttp` test server, sends `initialize` + `tools/list` + `tools/call` over stdin/stdout (including concurrent lines before `initialize` settles), and verifies `sessionBarrier` ordering and verbatim JSON-RPC responses.
- `pnpm build`, `pnpm typecheck`, and full `@sakti-code/server` test suite pass.

---

## Verification Gate (After Each Slice & Final Merge)
```bash
pnpm build
pnpm typecheck
pnpm --filter @sakti-code/server exec vp test run packages/server/src/mcp/ packages/server/src/__tests__/plan-mcp-missions.e2e.test.ts
```
