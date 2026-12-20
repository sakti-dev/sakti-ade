import type { ChatToolActivity, ExploreRun } from "~/contracts/chat";
import type { Approval, ScriptReceipt, StreamFrame } from "./stream-wire";

type TextRow = { id: string; kind: "text" | "thought"; markdown: string };
type ToolRow = { id: string; kind: "tool"; tool: ChatToolActivity };
type ScriptRow = { id: string; kind: "script"; script: ScriptReceipt };
type ChildRow = { id: string; kind: "child"; run: ExploreRun };
type PermissionRow = { id: string; kind: "approval"; approval: Approval; created: number };
type Part = TextRow | ToolRow | ScriptRow | ChildRow | PermissionRow;
export type TimelineRow =
  | TextRow
  | PermissionRow
  | { id: string; kind: "work"; parts: (ToolRow | ScriptRow)[] }
  | { id: string; kind: "subagents"; runs: ExploreRun[] };

export function projectTimeline(frames: readonly StreamFrame[], running: boolean) {
  const parts = new Map<string, Part>();
  const tools = new Map<number, ChatToolActivity>();
  const admitted = new Set<number>();
  const blocked = new Set<number>();
  const delegated = new Set<number>();
  let lastText: TextRow | undefined;
  let ended: number | undefined;
  let indexing = false;

  for (const frame of frames) {
    const { event } = frame;
    const id = String(frame.seq);
    switch (event.type) {
      case "index_preparing":
        indexing = true;
        break;
      case "index_ready":
        indexing = false;
        break;
      case "text_delta":
      case "thinking_delta": {
        const kind = event.type === "text_delta" ? "text" : "thought";
        if (lastText?.kind === kind) lastText.markdown += event.delta;
        else {
          lastText = { id, kind, markdown: event.delta };
          parts.set(id, lastText);
        }
        break;
      }
      case "script_updated": {
        const key = "script:" + event.script.script_id;
        const previous = parts.get(key);
        if (!previous) lastText = undefined;
        const script = {
          ...event.script,
          label:
            event.script.label ?? (previous?.kind === "script" ? previous.script.label : undefined),
        };
        parts.set(key, { id: key, kind: "script", script });
        break;
      }
      case "tool_started":
      case "tool_updated":
      case "tool_finished": {
        const tool = event.tool;
        const key = "tool:" + tool.ordinal;
        tools.set(tool.ordinal, tool);
        const show =
          admitted.has(tool.ordinal) || (tool.kind !== "command" && !blocked.has(tool.ordinal));
        if (show) {
          if (!parts.has(key)) lastText = undefined;
          parts.set(key, { id: key, kind: "tool", tool });
        }
        break;
      }
      case "tool_dispatched": {
        admitted.add(event.ordinal);
        const tool = tools.get(event.ordinal);
        const key = "tool:" + event.ordinal;
        if (tool && !parts.has(key)) {
          lastText = undefined;
          parts.set(key, { id: key, kind: "tool", tool });
        }
        break;
      }
      case "subagent_updated": {
        if (event.ordinal !== undefined) delegated.add(event.ordinal);
        const key = "child:" + event.run.id;
        if (!parts.has(key)) lastText = undefined;
        parts.set(key, { id: key, kind: "child", run: event.run });
        break;
      }
      case "approval_pending": {
        if (event.ordinal !== undefined) {
          blocked.add(event.ordinal);
          parts.delete("tool:" + event.ordinal);
        }
        lastText = undefined;
        const key = "approval:" + event.approval.approval_id;
        parts.set(key, {
          id: key,
          kind: "approval",
          approval: event.approval,
          created: frame.ts_ms,
        });
        break;
      }
      case "approval_resolved": {
        const key = "approval:" + event.approval_id;
        const previous = parts.get(key);
        if (previous?.kind === "approval")
          previous.approval = { ...previous.approval, status: event.status };
        break;
      }
      case "turn_finished":
        ended = frame.ts_ms;
        break;
    }
  }

  const rows: TimelineRow[] = [];
  for (const part of parts.values()) {
    const previous = rows.at(-1);
    if (part.kind === "script" || part.kind === "tool") {
      if (part.kind === "tool" && delegated.has(part.tool.ordinal)) continue;
      if (previous?.kind === "work") previous.parts.push(part);
      else rows.push({ id: "work:" + part.id, kind: "work", parts: [part] });
    } else if (part.kind === "child") {
      if (previous?.kind === "subagents") previous.runs.push(part.run);
      else rows.push({ id: "subagents:" + part.id, kind: "subagents", runs: [part.run] });
    } else {
      rows.push(part);
    }
  }
  const tail = rows.at(-1);
  const final = !running && tail?.kind === "text" ? tail : undefined;
  if (final && rows.length > 1) rows.pop();
  else if (final) rows.length = 0;
  return {
    rows,
    final: final?.markdown,
    hasText: [...parts.values()].some((part) => part.kind === "text"),
    started: frames[0]?.ts_ms,
    ended,
    indexing: running && indexing,
    pausedAt: rows.flatMap((row) =>
      row.kind === "approval" && row.approval.status === "pending" ? [row.created] : [],
    )[0],
  };
}

export function summarizeWork(parts: Extract<TimelineRow, { kind: "work" }>["parts"]) {
  const tools = parts.flatMap((part) => (part.kind === "tool" ? [part.tool] : []));
  const files = (...kinds: ChatToolActivity["kind"][]) =>
    new Set(
      tools
        .filter((tool) => kinds.includes(tool.kind))
        .map((tool) => (tool.path ? (tool.project ?? "") + ":" + tool.path : String(tool.ordinal))),
    ).size;
  const fileLabel = (count: number, verb: string) =>
    count ? verb + " " + count + (count === 1 ? " file" : " files") : "";
  const commands = tools.filter((tool) => tool.kind === "command");
  const running = commands.filter((tool) => tool.status === "running").length;
  const count = commands.length - running;
  const countKind = (...kinds: ChatToolActivity["kind"][]) =>
    tools.filter((tool) => kinds.includes(tool.kind)).length;
  const categories = [
    [countKind("search"), "searched the codebase"],
    [countKind("read"), fileLabel(files("read"), "read")],
    [countKind("edit", "write"), fileLabel(files("edit", "write"), "changed")],
    [count, "ran " + count + (count === 1 ? " command" : " commands")],
    [running, "running " + running + (running === 1 ? " command" : " commands")],
  ] as const;
  const selected = categories.filter(([size]) => size > 0).slice(0, 2);
  const remaining = tools.length - selected.reduce((sum, [size]) => sum + size, 0);
  const labels: string[] = selected.map(([, label]) => label);
  if (selected.length && remaining > 0)
    labels.push(remaining + (remaining === 1 ? " other action" : " other actions"));
  const summary = labels.join(", ");
  return summary
    ? summary.charAt(0).toUpperCase() + summary.slice(1)
    : tools.length
      ? tools.length + (tools.length === 1 ? " tool call" : " tool calls")
      : "Code Mode";
}
