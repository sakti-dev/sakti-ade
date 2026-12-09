import { readFileSync, writeFileSync } from "node:fs";

import { Tool } from "effect/ai";
import { describe, expect, it } from "vite-plus/test";

import { toAdvertisedJsonSchema } from "../advertised-json-schema.ts";
import type { McpWorkspaceKind } from "../mcp-invocation-context.ts";
import { MAX_PROXY_SCHEMA_BYTES, PROXY_DIRECT_TOOLS } from "../mcp-tool-exposure.ts";
import { ExploreToolkit } from "../toolkits/explore/tools.ts";
import { MissionToolkit } from "../toolkits/mission/tools.ts";
import { PlanToolkit } from "../toolkits/plan/tools.ts";
import { ToolSearchToolkit } from "../toolkits/tool-search/tools.ts";
import { WorkerToolkit } from "../toolkits/worker/tools.ts";

/**
 * Context-budget guard for the `/mcp` tool surface.
 *
 * Every advertised byte is spent from the harness's context window, so the exact
 * UTF-8 size of each `tools/list` entry is recorded in
 * `agent-context-budget.json`. Adding a tool, a parameter, or a longer
 * description fails CI until the snapshot is refreshed deliberately.
 *
 * Refresh with:
 * `SAKTI_UPDATE_CONTEXT_BUDGET=1 pnpm --filter @sakti-code/server exec vp test run src/mcp/__tests__/agent-context-budget.test.ts`
 */

/** Byte sizes for one tool entry or one toolkit listing, both shapes measured. */
interface ToolBudget {
  /** Bytes once `toAdvertisedJsonSchema` compacts the parameters. */
  readonly advertised: number;
  /** Bytes of the raw Effect-produced JSON Schema. */
  readonly raw: number;
}

/** Recorded budgets: per tool, per toolkit listing, and the whole surface. */
interface ContextBudget {
  readonly toolkits: Readonly<Record<string, ToolBudget>>;
  readonly tools: Readonly<Record<string, ToolBudget>>;
  readonly total: ToolBudget;
}

const SNAPSHOT_URL = new URL("agent-context-budget.json", import.meta.url);

const TOOLKITS = {
  ExploreToolkit,
  MissionToolkit,
  PlanToolkit,
  ToolSearchToolkit,
  WorkerToolkit,
} as const;

/** UTF-8 length of a value's JSON encoding: what the harness actually receives. */
const byteLength = (value: unknown): number =>
  new TextEncoder().encode(JSON.stringify(value)).byteLength;

/** One `tools/list` entry, in either the raw or the compacted shape. */
const entryFor = (tool: Tool.Any, advertised: boolean): unknown => ({
  description: Tool.getDescription(tool) ?? "",
  inputSchema: advertised
    ? toAdvertisedJsonSchema(Tool.getJsonSchema(tool))
    : Tool.getJsonSchema(tool),
  name: tool.name,
});

/** Current byte sizes of every entry the exposure layer can advertise. */
const measure = (): ContextBudget => {
  const tools: Record<string, ToolBudget> = {};
  const toolkits: Record<string, ToolBudget> = {};
  const allAdvertised: unknown[] = [];
  const allRaw: unknown[] = [];

  for (const [kitName, toolkit] of Object.entries(TOOLKITS)) {
    const advertisedEntries: unknown[] = [];
    const rawEntries: unknown[] = [];
    for (const tool of Object.values(toolkit.tools)) {
      const advertised = entryFor(tool, true);
      const raw = entryFor(tool, false);
      tools[tool.name] = {
        advertised: byteLength(advertised),
        raw: byteLength(raw),
      };
      advertisedEntries.push(advertised);
      rawEntries.push(raw);
    }
    toolkits[kitName] = {
      advertised: byteLength(advertisedEntries),
      raw: byteLength(rawEntries),
    };
    allAdvertised.push(...advertisedEntries);
    allRaw.push(...rawEntries);
  }

  return {
    toolkits,
    tools,
    total: { advertised: byteLength(allAdvertised), raw: byteLength(allRaw) },
  };
};

/** One flat map so a mismatch points at the exact tool and shape. */
const flatten = (budget: ContextBudget): Record<string, number> => {
  const flat: Record<string, number> = {};
  for (const [name, value] of Object.entries(budget.tools)) {
    flat[`tool:${name}:advertised`] = value.advertised;
    flat[`tool:${name}:raw`] = value.raw;
  }
  for (const [name, value] of Object.entries(budget.toolkits)) {
    flat[`toolkit:${name}:advertised`] = value.advertised;
    flat[`toolkit:${name}:raw`] = value.raw;
  }
  flat["total:advertised"] = budget.total.advertised;
  flat["total:raw"] = budget.total.raw;
  return flat;
};

/** The committed snapshot, normalized through `flatten`. */
const readSnapshot = (): Record<string, number> => {
  const parsed = JSON.parse(readFileSync(SNAPSHOT_URL, "utf-8")) as Partial<ContextBudget> & {
    readonly total?: ToolBudget;
  };
  const budget: ContextBudget = {
    toolkits: parsed.toolkits ?? {},
    tools: parsed.tools ?? {},
    total: parsed.total ?? { advertised: 0, raw: 0 },
  };
  return flatten(budget);
};

const writeSnapshot = (budget: ContextBudget): void => {
  const document = {
    $comment:
      "Byte budgets for the /mcp tool declarations. Refresh deliberately with SAKTI_UPDATE_CONTEXT_BUDGET=1.",
    toolkits: budget.toolkits,
    tools: budget.tools,
    total: budget.total,
  };
  writeFileSync(SNAPSHOT_URL, `${JSON.stringify(document, null, 2)}\n`);
};

/** Advertised entry for each tool, so role listings can be measured. */
const advertisedEntriesByName = (): ReadonlyMap<string, unknown> => {
  const entries = new Map<string, unknown>();
  for (const toolkit of Object.values(TOOLKITS)) {
    for (const tool of Object.values(toolkit.tools)) {
      entries.set(tool.name, entryFor(tool, true));
    }
  }
  return entries;
};

describe("agent context budget", () => {
  it("matches the recorded tools/list byte budget", () => {
    const measured = measure();

    if (process.env.SAKTI_UPDATE_CONTEXT_BUDGET === "1") {
      writeSnapshot(measured);
      return;
    }

    expect(flatten(measured)).toStrictEqual(readSnapshot());
  });

  it("fits each role's fixed deferred-proxy listing in the inline budget", () => {
    const entries = advertisedEntriesByName();

    for (const kind of [
      "mission",
      "plan",
      "worker",
    ] as const satisfies readonly McpWorkspaceKind[]) {
      const listing = PROXY_DIRECT_TOOLS[kind].map((name) => {
        const entry = entries.get(name);
        if (entry === undefined) {
          throw new Error(`${kind} advertises an unregistered tool: ${name}`);
        }
        return entry;
      });
      expect(byteLength(listing)).toBeLessThanOrEqual(MAX_PROXY_SCHEMA_BYTES);
    }
  });

  it("budgets every registered tool exactly once per shape", () => {
    const measured = measure();
    expect(new Set(Object.keys(measured.tools))).toStrictEqual(
      new Set([
        "complete_task",
        "create_mission",
        "explore",
        "get_mission",
        "launch_workers",
        "list_missions",
        "manage_task",
        "message_leader",
        "message_worker",
        "orchestration_status",
        "tool_call",
        "tool_search",
        "transition_mission",
        "update_todos",
      ]),
    );
    // Compaction never inflates a declaration, or the snapshot is meaningless.
    for (const [name, budget] of Object.entries(measured.tools)) {
      expect(budget.advertised, `${name} advertised size`).toBeLessThanOrEqual(budget.raw);
    }
  });
});
