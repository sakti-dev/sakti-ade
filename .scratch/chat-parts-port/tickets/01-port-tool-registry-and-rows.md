---
id: 01-port-tool-registry-and-rows
status: open
spec: ../spec.md
---

# Port Tool Registry & ToolSummaryRow (SolidJS v2)

## Goal

Port `tools/store.tsx`, `tools/index.ts`, `tools/shared.ts`, `tools/tool-summary-row.tsx`, and `tools/registry/*` from `/home/eekrain/CODE/sakti-code/apps/desktop/src/components/chat-area/tools/` into `apps/desktop/src/domains/chat/components/tools/`.

## Acceptance Criteria

- `ensureToolsRegistered`, `getToolDescriptor`, `normalizeToolName`, `isExploreTool`, `toToolPartData`, and `ToolSummaryRow` compile in SolidJS v2.
- Ported unit tests (`store.test.tsx`, `index.test.ts`, `tool-summary-row.test.tsx`) pass.
