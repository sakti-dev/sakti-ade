import { Effect } from "effect";
import { Tool } from "effect/ai";

import { toAdvertisedJsonSchema } from "./advertised-json-schema.ts";
import type { AdvertisedJsonSchema } from "./advertised-json-schema.ts";
import type { McpToolExposureMode, McpWorkspaceKind } from "./mcp-invocation-context.ts";
import { ExploreToolkit } from "./toolkits/explore/tools.ts";
import { MissionToolkit } from "./toolkits/mission/tools.ts";
import { PlanToolkit } from "./toolkits/plan/tools.ts";
import { TOOL_CALL, TOOL_SEARCH } from "./toolkits/tool-search/tools.ts";
import { WorkerToolkit } from "./toolkits/worker/tools.ts";

/**
 * Tool exposure strategies for `/mcp`.
 *
 * Small role surfaces are advertised wholesale (`"full"`). Larger ones are
 * advertised as a fixed core plus a discovery tool, either by unlocking tools in
 * `tools/list` and announcing the change (`"deferred"`, which needs an SSE
 * stream) or by proxying calls through `tool_call` inside a fixed byte budget
 * (`"deferred-proxy"`, for harnesses that cap inline MCP results).
 */

/** Matches returned by one `tool_search` call. */
export const MAX_RESULTS = 10;

/**
 * Inline payload budget for `"deferred-proxy"` search results.
 *
 * Antigravity truncates tool results around 10 KB, so the packed
 * `{ name, description, inputSchema }` list is kept comfortably below it.
 * The Mission role's fixed listing (five lifecycle tools with their full
 * task-spec schemas plus `orchestration_status`, `tool_search`, `tool_call`)
 * already weighs ~8.3 KB, so the budget keeps a ~1.5 KB margin instead of
 * hiding Leader tools from proxy sessions.
 */
export const MAX_PROXY_SCHEMA_BYTES = 8500;

/** Bounded LRU of sessions with unlocked tools. */
export const MAX_SESSIONS = 256;

/** Name weight when the query token equals the tool name exactly. */
const NAME_EXACT_SCORE = 100;

/** Name weight when the query token appears inside the tool name. */
const NAME_SUBSTRING_SCORE = 3;

/** Description weight when the query token appears in the description. */
const DESCRIPTION_SUBSTRING_SCORE = 1;

/** Description lengths tried, in order, while packing the proxy budget. */
const PROXY_DESCRIPTION_LIMITS = [160, 80] as const;

/** Tools each role owns; every one of them is guarded by `McpToolAccess`. */
export const CORE_TOOLS: Readonly<Record<McpWorkspaceKind, readonly string[]>> = {
  mission: [
    "transition_mission",
    "launch_workers",
    "message_worker",
    "manage_task",
    "orchestration_status",
    "explore",
  ],
  plan: ["create_mission", "list_missions", "get_mission", "explore"],
  worker: ["message_leader", "complete_task", "update_todos"],
};

/** `"deferred"` listing for a role: its core tools plus `tool_search`. */
export const DIRECT_TOOLS: Readonly<Record<McpWorkspaceKind, readonly string[]>> = {
  mission: [...CORE_TOOLS.mission, TOOL_SEARCH],
  plan: [...CORE_TOOLS.plan, TOOL_SEARCH],
  worker: [...CORE_TOOLS.worker, TOOL_SEARCH],
};

/** `"deferred-proxy"` listing for a role: `DIRECT_TOOLS` plus `tool_call`. */
export const PROXY_DIRECT_TOOLS: Readonly<Record<McpWorkspaceKind, readonly string[]>> = {
  mission: [...DIRECT_TOOLS.mission, TOOL_CALL],
  plan: [...DIRECT_TOOLS.plan, TOOL_CALL],
  worker: [...DIRECT_TOOLS.worker, TOOL_CALL],
};

/** The tools `tools/list` shows first, before any discovery call. */
export const directToolsFor = (
  kind: McpWorkspaceKind,
  mode: McpToolExposureMode,
): readonly string[] => {
  if (mode === "full") {
    return CORE_TOOLS[kind];
  }
  if (mode === "deferred-proxy") {
    return PROXY_DIRECT_TOOLS[kind];
  }
  return DIRECT_TOOLS[kind];
};

/**
 * One searchable tool: the same `name` / `description` / `inputSchema` triple
 * `tools/list` advertises, so the proxy stays byte-comparable with a direct
 * listing.
 */
export interface ToolCatalogEntry {
  /** Tool name as registered with `McpServer`. */
  readonly name: string;
  /** Advertised description; empty when the tool has none. */
  readonly description: string;
  /** Raw Effect-produced JSON Schema for the parameters. */
  readonly inputSchema: AdvertisedJsonSchema;
}

/** A tool match in `"full"` and `"deferred"` modes. */
export interface ListedToolMatch {
  readonly name: string;
  readonly description: string;
}

/** A tool match in `"deferred-proxy"` mode, packed within the byte budget. */
export interface ProxyToolMatch extends ListedToolMatch {
  readonly inputSchema?: AdvertisedJsonSchema;
}

/** Result of one `tool_search` call, shaped by the negotiated mode. */
export type ToolSearchResult =
  | {
      readonly mode: "full" | "deferred";
      readonly tools: readonly ListedToolMatch[];
    }
  | {
      readonly mode: "deferred-proxy";
      readonly bytes: number;
      readonly tools: readonly ProxyToolMatch[];
    };

/** Caller-supplied scope for one `tool_search` call. */
export interface ToolSearchRequest {
  /** Negotiated exposure mode for the request. */
  readonly mode: McpToolExposureMode;
  /** Tool names the caller's role may use; anything else is not a candidate. */
  readonly allowedTools: readonly string[];
}

/** Scope needed to compute the currently advertised tools. */
export interface ListedToolsRequest {
  readonly kind: McpWorkspaceKind;
  readonly mode: McpToolExposureMode;
}

/** Signals `notifications/tools/list_changed` to the connected harness. */
export type AnnounceListChanged = () => Effect.Effect<void>;

/** Default notifier for transports that cannot stream server notifications. */
const NO_ANNOUNCEMENT: AnnounceListChanged = () => Effect.succeed(undefined);

/** Construction options; every field defaults to production behavior. */
export interface McpToolExposureOptions {
  /** Emits `notifications/tools/list_changed`; a no-op when omitted. */
  readonly announceListChanged?: AnnounceListChanged;
  /** Searchable catalog; defaults to the registered Sakti toolkits. */
  readonly catalog?: readonly ToolCatalogEntry[];
  /** Session LRU bound; defaults to `MAX_SESSIONS`. */
  readonly maxSessions?: number;
}

/** UTF-8 length of a value's JSON encoding, the unit the budget is measured in. */
export const jsonByteLength = (value: unknown): number => {
  const text = JSON.stringify(value);
  return text === undefined ? 0 : new TextEncoder().encode(text).byteLength;
};

/** Snapshot of one registered tool, ready to be searched or advertised. */
export const catalogEntryOf = (tool: Tool.Any): ToolCatalogEntry => ({
  description: Tool.getDescription(tool) ?? "",
  inputSchema: Tool.getJsonSchema(tool),
  name: tool.name,
});

const catalogOf = (
  ...toolkits: readonly { readonly tools: Record<string, Tool.Any> }[]
): readonly ToolCatalogEntry[] => {
  const entries: ToolCatalogEntry[] = [];
  for (const toolkit of toolkits) {
    for (const tool of Object.values(toolkit.tools)) {
      entries.push(catalogEntryOf(tool));
    }
  }
  return entries;
};

/**
 * Every tool the exposure layer can discover. `tool_search` and `tool_call` are
 * excluded: they are the discovery surface, not discoverable tools.
 */
const SAKTI_CATALOG: readonly ToolCatalogEntry[] = catalogOf(
  PlanToolkit,
  MissionToolkit,
  WorkerToolkit,
  ExploreToolkit,
);

/** Lower-cased, de-duplicated query tokens. */
const tokenize = (query: string): readonly string[] => [
  ...new Set(
    query
      .toLowerCase()
      .split(/\s+/u)
      .filter((token) => token.length > 0),
  ),
];

/** Relevance of one catalog entry against the query tokens. */
const scoreEntry = (entry: ToolCatalogEntry, tokens: readonly string[]): number => {
  const name = entry.name.toLowerCase();
  const description = entry.description.toLowerCase();
  let score = 0;
  for (const token of tokens) {
    if (name === token) {
      score += NAME_EXACT_SCORE;
    } else if (name.includes(token)) {
      score += NAME_SUBSTRING_SCORE;
    }
    if (description.includes(token)) {
      score += DESCRIPTION_SUBSTRING_SCORE;
    }
  }
  return score;
};

/** Cuts `description` down to `maxChars`, marking the removal with an ellipsis. */
const truncateDescription = (description: string, maxChars: number): string =>
  description.length <= maxChars
    ? description
    : `${description.slice(0, Math.max(0, maxChars - 3))}...`;

/**
 * Candidate shapes for one proxied tool, most informative first: the full
 * declaration, then the same entry without its schema, then progressively
 * shorter descriptions.
 */
const proxyVariants = (entry: ToolCatalogEntry): readonly ProxyToolMatch[] => {
  const variants: ProxyToolMatch[] = [
    {
      description: entry.description,
      inputSchema: toAdvertisedJsonSchema(entry.inputSchema),
      name: entry.name,
    },
    { description: entry.description, name: entry.name },
  ];
  for (const limit of PROXY_DESCRIPTION_LIMITS) {
    variants.push({
      description: truncateDescription(entry.description, limit),
      name: entry.name,
    });
  }
  return variants;
};

/**
 * Packs matches into `budget` bytes of JSON, degrading each entry only as far
 * as needed to fit it. Entries that do not fit even when truncated are dropped,
 * so the returned payload is always within the budget.
 */
export const packProxyTools = (
  entries: readonly ToolCatalogEntry[],
  budget: number,
): { readonly bytes: number; readonly tools: readonly ProxyToolMatch[] } => {
  const tools: ProxyToolMatch[] = [];
  // A JSON array costs two brackets plus one comma between elements.
  let bytes = jsonByteLength([]);
  for (const entry of entries) {
    for (const variant of proxyVariants(entry)) {
      const growth = jsonByteLength(variant) + (tools.length === 0 ? 0 : 1);
      if (bytes + growth <= budget) {
        tools.push(variant);
        bytes += growth;
        break;
      }
    }
  }
  return { bytes, tools };
};

/** Insertion-ordered LRU of session ids to the tools they unlocked. */
interface SessionToolUnlocks {
  /** Records that `sessionId` may now list `toolName`. */
  readonly add: (sessionId: string, toolName: string) => void;
  /** True when `sessionId` discovered `toolName`. */
  readonly has: (sessionId: string, toolName: string) => boolean;
  /** Names unlocked for `sessionId`, in discovery order. */
  readonly names: (sessionId: string) => readonly string[];
  /** Number of tracked sessions; never above the LRU bound. */
  readonly size: () => number;
}

const makeSessionToolUnlocks = (limit: number): SessionToolUnlocks => {
  const maxSessions = Math.max(1, limit);
  const sessions = new Map<string, Set<string>>();

  const add = (sessionId: string, toolName: string): void => {
    const unlocked = sessions.get(sessionId);
    if (unlocked === undefined) {
      if (sessions.size >= maxSessions) {
        const oldest = sessions.keys().next();
        if (!oldest.done) {
          sessions.delete(oldest.value);
        }
      }
      sessions.set(sessionId, new Set([toolName]));
      return;
    }
    // Re-inserting moves the session to the most recently used end.
    sessions.delete(sessionId);
    unlocked.add(toolName);
    sessions.set(sessionId, unlocked);
  };

  return {
    add,
    has: (sessionId, toolName) => sessions.get(sessionId)?.has(toolName) ?? false,
    names: (sessionId) => [...(sessions.get(sessionId) ?? [])],
    size: () => sessions.size,
  };
};

/**
 * Decides which tools a harness sees and how much of each declaration it gets.
 *
 * `search` is the only mutator: in `"deferred"` it unlocks matches for the
 * session and announces the change, and in `"deferred-proxy"` it returns the
 * matches inline and leaves the advertised surface untouched.
 */
export class McpToolExposure {
  readonly #announceListChanged: AnnounceListChanged;
  readonly #catalog: readonly ToolCatalogEntry[];
  readonly #sessions: SessionToolUnlocks;

  constructor(options: McpToolExposureOptions = {}) {
    this.#announceListChanged = options.announceListChanged ?? NO_ANNOUNCEMENT;
    this.#catalog = options.catalog ?? SAKTI_CATALOG;
    this.#sessions = makeSessionToolUnlocks(options.maxSessions ?? MAX_SESSIONS);
  }

  /** Default exposure state: the registered toolkits and no notifier. */
  static readonly make = (options?: McpToolExposureOptions): McpToolExposure =>
    new McpToolExposure(options);

  /** Number of sessions currently holding unlocked tools. */
  get sessionCount(): number {
    return this.#sessions.size();
  }

  /**
   * Ranks the caller's tools against `query`.
   *
   * An empty query lists everything the caller may use, which is what a model
   * asks for when it has no specific tool in mind. In `"deferred"` mode the
   * matches are unlocked for `sessionId` and announced; in `"deferred-proxy"`
   * they are packed into the inline byte budget for direct invocation through
   * `tool_call`.
   */
  search = (
    sessionId: string,
    query: string,
    request: ToolSearchRequest,
  ): Effect.Effect<ToolSearchResult> => {
    const matches = this.rank(query, request.allowedTools);
    if (request.mode === "deferred-proxy") {
      const packed = packProxyTools(matches, MAX_PROXY_SCHEMA_BYTES);
      return Effect.succeed({
        bytes: packed.bytes,
        mode: "deferred-proxy",
        tools: packed.tools,
      });
    }
    const tools: ListedToolMatch[] = matches.map((entry) => ({
      description: entry.description,
      name: entry.name,
    }));
    if (request.mode === "full") {
      // Everything is already advertised, so there is nothing to unlock.
      return Effect.succeed({ mode: "full", tools });
    }
    for (const entry of matches) {
      this.#sessions.add(sessionId, entry.name);
    }
    if (matches.length === 0) {
      return Effect.succeed({ mode: "deferred", tools });
    }
    return this.#announceListChanged().pipe(Effect.as({ mode: "deferred" as const, tools }));
  };

  /** True when `tools/list` may advertise `toolName` to `sessionId`. */
  isListed = (sessionId: string, toolName: string, mode: McpToolExposureMode): boolean =>
    mode === "full" ? true : this.#sessions.has(sessionId, toolName);

  /**
   * The tool names `tools/list` returns right now: the role's direct tools plus
   * whatever the session discovered. `"deferred-proxy"` never grows, which is
   * what keeps its listing stable for harnesses that cache it.
   */
  listedTools = (sessionId: string, request: ListedToolsRequest): readonly string[] => {
    const direct = directToolsFor(request.kind, request.mode);
    if (request.mode !== "deferred") {
      return [...direct];
    }
    const unlocked = this.#sessions.names(sessionId).filter((name) => !direct.includes(name));
    return [...direct, ...unlocked];
  };

  /** Ranked, filtered, capped catalog entries for one query. */
  private readonly rank = (
    query: string,
    allowedTools: readonly string[],
  ): readonly ToolCatalogEntry[] => {
    const allowed = new Set(allowedTools);
    const tokens = tokenize(query);
    const scored: {
      readonly entry: ToolCatalogEntry;
      readonly score: number;
    }[] = [];
    for (const entry of this.#catalog) {
      if (!allowed.has(entry.name)) {
        continue;
      }
      const score = tokens.length === 0 ? 0 : scoreEntry(entry, tokens);
      if (tokens.length > 0 && score === 0) {
        continue;
      }
      scored.push({ entry, score });
    }
    scored.sort(
      (left, right) => right.score - left.score || left.entry.name.localeCompare(right.entry.name),
    );
    return scored.slice(0, MAX_RESULTS).map(({ entry }) => entry);
  };
}
