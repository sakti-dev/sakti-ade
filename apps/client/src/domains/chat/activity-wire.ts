import type { ChatActivity, ChatToolActivity, ExploreRun } from "~/contracts/chat";

const positive = (n: unknown): n is number =>
  typeof n === "number" && Number.isSafeInteger(n) && n > 0;
const record = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value);

function exploreRun(value: unknown): value is ExploreRun {
  return (
    record(value) &&
    typeof value.id === "string" &&
    /^[a-zA-Z0-9_-]{1,80}$/.test(value.id) &&
    (value.preset === undefined ||
      (typeof value.preset === "string" && /^[a-z][a-z0-9_-]{0,63}$/.test(value.preset))) &&
    (value.provider === undefined ||
      (typeof value.provider === "string" && /^[a-z][a-z0-9-]{0,63}$/.test(value.provider))) &&
    (value.model === undefined ||
      (typeof value.model === "string" && value.model.length > 0 && value.model.length <= 256)) &&
    (value.started_ms === undefined || positive(value.started_ms)) &&
    (value.ended_ms === undefined || value.ended_ms === null || positive(value.ended_ms)) &&
    typeof value.title === "string" &&
    !!value.title.trim() &&
    value.title.length <= 128 &&
    typeof value.task === "string" &&
    !!value.task.trim() &&
    value.task.length <= 8192 &&
    typeof value.reply === "string" &&
    value.reply.length <= 32768 &&
    (value.status === "running" ||
      value.status === "completed" ||
      value.status === "failed" ||
      value.status === "interrupted")
  );
}

const subagentToolNames = new Set(["explore", "delegate_subagent", "subagent", "subagent.run"]);

function toolActivity(value: unknown): value is ChatToolActivity {
  return (
    record(value) &&
    positive(value.ordinal) &&
    value.ordinal <= 512 &&
    (value.name === undefined ||
      (typeof value.name === "string" &&
        value.name.length <= 64 &&
        /^[a-z][a-z0-9_]*(\.[a-z][a-z0-9_]*)*$/.test(value.name))) &&
    (value.explore_run === undefined ||
      (typeof value.name === "string" &&
        subagentToolNames.has(value.name) &&
        exploreRun(value.explore_run))) &&
    (value.kind === "read" ||
      value.kind === "edit" ||
      value.kind === "write" ||
      value.kind === "search" ||
      value.kind === "command" ||
      value.kind === "other") &&
    (value.path === null ||
      (value.name === "bash" &&
        value.kind === "command" &&
        typeof value.path === "string" &&
        /^\/workspace\/wt-[0-9a-f]{24}$/.test(value.path)) ||
      (value.path === "." &&
        (value.name === "ls" || value.name === "find" || value.name === "grep")) ||
      (typeof value.path === "string" &&
        value.path.length <= 256 &&
        !!value.path.trim() &&
        !Array.from(value.path).some((char) => {
          const code = char.charCodeAt(0);
          return char === "\\" || code < 32 || (code >= 127 && code <= 159);
        }) &&
        value.path
          .split("/")
          .every(
            (component) =>
              component !== "" &&
              component !== "." &&
              component !== ".." &&
              component.toLowerCase() !== ".git",
          ))) &&
    (value.status === "running" ||
      value.status === "pending_approval" ||
      value.status === "completed" ||
      value.status === "failed" ||
      value.status === "interrupted")
  );
}

export function isChatActivity(value: unknown): value is ChatActivity {
  return (
    record(value) &&
    (value.thinking === undefined ||
      (typeof value.thinking === "string" &&
        !!value.thinking.trim() &&
        value.thinking.length <= 8192)) &&
    (value.started_ms === 0 || positive(value.started_ms)) &&
    (value.ended_ms === null ||
      ((value.ended_ms === 0 || positive(value.ended_ms)) && value.ended_ms >= value.started_ms)) &&
    Array.isArray(value.calls) &&
    value.calls.length <= 64 &&
    value.calls.every(toolActivity) &&
    value.calls.every(
      (item, index, calls) => index === 0 || item.ordinal > calls[index - 1].ordinal,
    ) &&
    typeof value.truncated === "boolean"
  );
}
