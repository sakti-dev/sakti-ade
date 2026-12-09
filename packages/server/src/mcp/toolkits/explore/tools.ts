import { Schema } from "effect";
import { Tool, Toolkit } from "effect/ai";

import { MissionError } from "../../../mission/mission-service.ts";

/**
 * Read-only explore subagent toolkit shared by **Plan** and **Mission**
 * workspaces. Runs in the active workspace or an external `cwd` (e.g. a
 * cloned `/tmp` repo) with automatic `codedb` indexing.
 */
const Explore = Tool.make("explore", {
  description:
    "Run a read-only explore subagent (build model + CodeDB) in the workspace or an external directory (e.g. `/tmp/repo`) and return a concise summary.",
  failure: MissionError,
  parameters: Schema.Struct({
    cwd: Schema.optional(Schema.String).pipe(
      Schema.annotate({
        description:
          "Directory to explore (defaults to workspace; e.g. `/tmp/repo`).",
      })
    ),
    task: Schema.String.pipe(
      Schema.annotate({
        description: "Research question or brief for the explore subagent.",
      })
    ),
  }),
  success: Schema.Unknown,
});

export const ExploreToolkit = Toolkit.make(Explore);

export type ExploreToolHandlers = Toolkit.HandlersFrom<
  Toolkit.Tools<typeof ExploreToolkit>
>;
