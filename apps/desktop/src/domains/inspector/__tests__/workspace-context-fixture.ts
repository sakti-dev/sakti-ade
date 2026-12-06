import type { WorkspaceContextDto } from "@sakti-code/server";

/**
 * Shared `GET /workspaces/:id/context` fixture: characters map exactly onto
 * the estimated token shares so the Context tests can assert the proportional
 * split without re-deriving it.
 */

export const CONTEXT_WORKSPACE_ID = "sakti-code:plan";

export const fixtureContext = (
  overrides: Partial<WorkspaceContextDto> = {}
): WorkspaceContextDto => ({
  availableCommands: [
    { description: "Compress the conversation so far", name: "compact" },
  ],
  history: [
    {
      chars: 4020,
      id: "turn-1:user",
      label: "USER",
      payload:
        "Simplify the session store so each workspace tracks one thread.",
      payloadKind: "text",
      preview:
        "Simplify the session store so each workspace tracks one thread.",
      role: "user",
      status: "completed",
      turnId: "turn-1",
      turnSeq: 1,
    },
    {
      chars: 2000,
      id: "turn-1:block-text",
      label: "ASSISTANT",
      payload: '{"kind":"text","text":"Removed the nested tab hierarchy."}',
      payloadKind: "json",
      preview: "Removed the nested tab hierarchy.",
      role: "assistant",
      status: "settled",
      turnId: "turn-1",
      turnSeq: 1,
    },
    {
      chars: 400,
      id: "turn-1:block-tool",
      label: "TOOL · edit",
      payload: '{"kind":"tool_call","title":"edit session.ts"}',
      payloadKind: "json",
      preview: "edit session.ts",
      role: "tool",
      status: "settled",
      turnId: "turn-1",
      turnSeq: 1,
    },
    {
      chars: 120,
      id: "turn-2:block-notice",
      label: "COMPACTION",
      payload:
        '{"kind":"notice","tone":"info","label":"Context compacted","detail":"Summarized 4 turns"}',
      payloadKind: "json",
      preview: "Context compacted — Summarized 4 turns",
      role: "notice",
      status: "settled",
      turnId: "turn-2",
      turnSeq: 2,
    },
  ],
  historyChars: 6420,
  kind: "plan",
  name: "Plan",
  root: "/tmp/sakti",
  system: [
    {
      chars: 9000,
      detail: "Repo instruction",
      id: "instruction:AGENTS.md",
      kind: "instruction",
      label: "AGENTS.md",
      path: "AGENTS.md",
      preview:
        "# Agent Instructions\nRead PRODUCT.md before changing behaviour.",
      truncated: false,
    },
    {
      chars: 2500,
      detail: "plan",
      id: "role_brief",
      kind: "role_brief",
      label: "Plan role brief",
      path: null,
      preview: "Role: Plan\nWorkspace: Plan",
      truncated: false,
    },
    {
      chars: 500,
      detail: "Compress the conversation so far",
      id: "acp_command:compact",
      kind: "acp_command",
      label: "/compact",
      path: null,
      preview: "/compact\nCompress the conversation so far",
      truncated: false,
    },
  ],
  systemChars: 12_000,
  usage: {
    estimated: true,
    segments: [
      { chars: 12_000, id: "system", label: "System", tokens: 12_000 },
      { chars: 4020, id: "user", label: "User", tokens: 4020 },
      {
        chars: 2400,
        id: "assistant",
        label: "Assistant / Tools",
        tokens: 2400,
      },
    ],
    size: 400_000,
    used: 18_420,
  },
  workspaceId: CONTEXT_WORKSPACE_ID,
  ...overrides,
});

/** A workspace whose ACP session has not reported usage yet. */
export const fixtureEmptyUsage = (): WorkspaceContextDto =>
  fixtureContext({
    history: [],
    historyChars: 0,
    usage: {
      estimated: true,
      segments: [],
      size: null,
      used: null,
    },
  });
