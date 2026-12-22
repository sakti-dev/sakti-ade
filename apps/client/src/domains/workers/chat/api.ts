import { hostOrigin } from "~/shared/host/host-connection";
import { record, sameSelection } from "~/domains/mission/wire";
import type { AgentSelection } from "~/contracts/agent-selection";
import type { ReferenceScope } from "~/domains/mission/specify/references";
import { workerHandoff } from "./handoff";
import { isWorkerMessage, workerPage, type WorkerSnapshot, type WorkerTarget } from "./wire";

export class WorkerChatError extends Error {
  constructor(readonly code: string) {
    super(code);
  }
}

function path(target: Omit<WorkerTarget, "attempt">) {
  return (
    "/v1/missions/" +
    encodeURIComponent(target.mission) +
    "/work-slices/" +
    encodeURIComponent(target.slice)
  );
}

async function request(path: string, signal: AbortSignal, body?: object): Promise<unknown> {
  const response = await fetch(hostOrigin + path, {
    cache: "no-store",
    redirect: "error",
    signal: AbortSignal.any([signal, AbortSignal.timeout(5000)]),
    ...(body
      ? {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify(body),
        }
      : {}),
  });
  const value: unknown = await response.json();
  if (body ? response.status === 202 || response.status === 200 : response.status === 200)
    return value;
  if (response.status < 500 && record(value) && typeof value.code === "string")
    throw new WorkerChatError(value.code);
  throw new Error("Worker chat unavailable");
}

export async function loadHandoff(
  target: WorkerTarget,
  projects: ReferenceScope["projects"],
  signal: AbortSignal,
) {
  const query = "?attempt_id=" + encodeURIComponent(target.attempt);
  return workerHandoff(
    await request(path(target) + "/chat/handoff" + query, signal),
    target,
    projects,
  );
}

export async function loadTranscript(
  target: WorkerTarget,
  owner: AbortSignal,
): Promise<WorkerSnapshot> {
  const signal = AbortSignal.any([owner, AbortSignal.timeout(10000)]);
  let afterMessage = 0,
    afterReply = 0;
  const messages: WorkerSnapshot["messages"] = [],
    replies: WorkerSnapshot["replies"] = [];
  let page: WorkerSnapshot;
  do {
    const query =
      "?attempt_id=" +
      target.attempt +
      "&after_message=" +
      afterMessage +
      "&after_reply=" +
      afterReply +
      "&limit=25";
    page = workerPage(
      await request(path(target) + "/chat" + query, signal),
      target,
      afterMessage,
      afterReply,
    );
    messages.push(...page.messages);
    replies.push(...page.replies);
    afterMessage = page.messages.at(-1)?.sequence ?? afterMessage;
    afterReply = page.replies.at(-1)?.generation ?? afterReply;
  } while (page.next_message_cursor !== null || page.next_reply_cursor !== null);
  return { ...page, messages, replies };
}

export type WorkerWrite =
  | {
      kind: "message";
      requestId: string;
      text: string;
      selection?: AgentSelection;
      dismissApprovals?: readonly string[];
    }
  | { kind: "finish" | "stop" | "resume" | "help"; requestId: string };

export async function writeChat(target: WorkerTarget, op: WorkerWrite, signal: AbortSignal) {
  const identity = { attempt_id: target.attempt, request_id: op.requestId };
  const base = path(target) + "/chat";
  if (op.kind === "message") {
    const x = await request(base + "/messages", signal, {
      ...identity,
      text: op.text,
      selection: op.selection,
    });
    if (
      !isWorkerMessage(x, target.attempt) ||
      x.request_id !== op.requestId ||
      x.text !== op.text ||
      (op.selection && !sameSelection(x.selection ?? null, op.selection))
    )
      throw new Error("Invalid Worker message receipt");
    return;
  }
  const x =
    op.kind === "finish"
      ? await request(base + "/finish", signal, identity)
      : await request(
          "/v1/missions/" +
            encodeURIComponent(target.mission) +
            "/workers/" +
            encodeURIComponent(target.attempt) +
            "/" +
            op.kind,
          signal,
          { request_id: op.requestId },
        );
  if (
    !record(x) ||
    x.request_id !== identity.request_id ||
    (op.kind === "finish" && x.attempt_id !== identity.attempt_id)
  )
    throw new Error("Invalid Worker action receipt");
}

export async function dismissWorkerApprovals(ids: readonly string[], owner: AbortSignal) {
  await Promise.all(
    ids.map(async (id) => {
      const response = await fetch(
        hostOrigin + "/v1/codemode/approvals/" + encodeURIComponent(id),
        {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ decision: "deny" }),
          signal: AbortSignal.any([owner, AbortSignal.timeout(5000)]),
        },
      );
      if (!response.ok && ![404, 409, 410].includes(response.status))
        throw new Error("Permission dismissal unavailable");
    }),
  );
}
