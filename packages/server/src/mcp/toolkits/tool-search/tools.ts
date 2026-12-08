import { Schema } from "effect";
import { McpSchema, Tool, Toolkit } from "effect/ai";

import { MissionError } from "../../../mission/mission-service.ts";

/**
 * Discovery toolkit: the two tools a harness sees when Sakti defers most of its
 * surface.
 *
 * `tool_search` tells the model what exists, and `tool_call` runs a tool whose
 * declaration was not advertised inline. Both are thin: the exposure layer
 * decides what a role may discover, and `McpToolAccess` still gates every
 * delegated call.
 */

/** Non-discoverable tool a `"deferred"` caller uses to unlock tools. */
export const TOOL_SEARCH = "tool_search";

/** Non-discoverable tool a `"deferred-proxy"` caller uses to invoke tools. */
export const TOOL_CALL = "tool_call";

/**
 * A `tool_call` that names an unknown tool, a tool outside the caller's role, or
 * one of the discovery tools themselves.
 */
export class ToolCallError extends Schema.TaggedError<ToolCallError>()("ToolCallError", {
  message: Schema.String,
}) {}

const ToolSearch = Tool.make(TOOL_SEARCH, {
  description:
    "Search Sakti's tool catalog by name or intent. Matching tools become callable immediately; prefer this over guessing tool names when the tool you need is not listed.",
  parameters: Schema.Struct({
    query: Schema.String.pipe(
      Schema.annotate({
        description:
          'What you want to do, in a few words (e.g. "create mission" or "message worker"). An empty query lists every tool available to this workspace.',
      }),
    ),
  }),
  success: Schema.Unknown,
});

const ToolCall = Tool.make(TOOL_CALL, {
  description:
    "Invoke a tool returned by `tool_search` by name. The tool's own access rules still apply, so a call outside this workspace's role fails.",
  failure: Schema.Union([McpSchema.McpError, MissionError, ToolCallError]),
  parameters: Schema.Struct({
    arguments: Schema.Record(Schema.String, Schema.Unknown).pipe(
      Schema.annotate({
        description:
          "Arguments for the target tool, matching the `inputSchema` that `tool_search` reported for it.",
      }),
    ),
    name: Schema.String.pipe(
      Schema.annotate({ description: "Target tool name from `tool_search`." }),
    ),
  }),
  success: Schema.Unknown,
});

export const ToolSearchToolkit = Toolkit.make(ToolSearch, ToolCall);

export type ToolSearchToolHandlers = Toolkit.HandlersFrom<Toolkit.Tools<typeof ToolSearchToolkit>>;
