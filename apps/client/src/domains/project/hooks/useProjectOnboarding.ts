import type { PermissionMode } from "~/contracts/permission-mode";
import type { AgentSelection } from "~/contracts/agent-selection";
import { cleanup, signal } from "nsh";
import { hostOrigin } from "~/shared/host/host-connection";
import { PermissionChangeError } from "~/domains/chat/permission-control";
import { isProjectId } from "../projects-api";

type Session = {
  attempt: string;
  permission_mode?: PermissionMode;
  state: "running" | "discussing" | "ready" | "failed" | "done";
  history: {
    turn_id?: string;
    continuation_ids?: string[];
    selection?: AgentSelection;
    user: string;
    assistant: string;
  }[];
  branch?: string;
  changes?: unknown;
  proposal?: {
    id: string;
    summary: string;
    confirmed: boolean;
    paths: string[];
    workflow_summary?: string | null;
  };
  notice: string | null;
  workflow_summary?: string | null;
};

type Status = { mission_id?: string | null } & (
  | { session: Session }
  | {
      session: null;
      changes: { token: string; entries: string[]; can_commit: boolean };
      has_agents: boolean;
      has_config: boolean;
    }
);

type Action =
  | { action: "prepare"; permission_mode?: PermissionMode }
  | { action: "start"; token: string; commit_existing: boolean; permission_mode?: PermissionMode }
  | { action: "set_permission_mode"; attempt: string; permission_mode: PermissionMode }
  | { action: "message"; text: string; selection?: AgentSelection }
  | { action: "confirm"; proposal_id: string }
  | { action: "stop"; attempt: string }
  | { action: "complete"; attempt: string };

export function useProjectOnboarding(target: { projectId: string } | { missionId: string }) {
  const current = signal<Status | null>(null);
  const busy = signal(false);
  const issue = signal("");
  const text = signal("");
  const life = new AbortController();
  const path =
    "projectId" in target
      ? "/v1/projects/" + encodeURIComponent(target.projectId)
      : "/v1/missions/" + encodeURIComponent(target.missionId);
  const url = hostOrigin + path + "/onboarding";
  let timer: ReturnType<typeof setTimeout> | undefined;
  cleanup(() => {
    life.abort();
    clearTimeout(timer);
  });
  const session = () => current()?.session;
  const preflight = () => {
    const status = current();
    return status?.session === null ? status : null;
  };

  async function refresh() {
    clearTimeout(timer);
    try {
      const response = await fetch(url, {
        signal: AbortSignal.any([life.signal, AbortSignal.timeout(5000)]),
        cache: "no-store",
      });
      if (!response.ok) throw new Error((await response.json()).message);
      const status: Status = await response.json();
      if (life.signal.aborted) return;
      current.set(status);
    } catch (error) {
      if (!life.signal.aborted)
        issue.set(error instanceof Error ? error.message : "Could not check setup.");
    } finally {
      if (!life.signal.aborted && session()?.state === "running") {
        timer = setTimeout(() => void refresh(), 500);
      }
    }
  }

  async function submit(action: Action) {
    if (busy() || life.signal.aborted) return;
    busy.set(true);
    issue.set("");
    try {
      const response = await fetch(url, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(action),
        signal: AbortSignal.any([life.signal, AbortSignal.timeout(30000)]),
      });
      if (!response.ok) throw new Error((await response.json()).message);
      const result = await response.json();
      if (action.action === "message" && text() === action.text) text.set("");
      return isProjectId(result.mission_id) ? result.mission_id : null;
    } catch (error) {
      if (!life.signal.aborted)
        issue.set(error instanceof Error ? error.message : "Could not update setup.");
    } finally {
      if (!life.signal.aborted) {
        await refresh();
        busy.set(false);
      }
    }
  }

  async function setPermission(mode: PermissionMode) {
    const run = session();
    if (!run)
      throw new PermissionChangeError(
        "stale_attempt",
        "This Onboarding attempt is no longer available.",
      );
    let response: Response;
    try {
      response = await fetch(url, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          action: "set_permission_mode",
          attempt: run.attempt,
          permission_mode: mode,
        }),
        signal: AbortSignal.any([life.signal, AbortSignal.timeout(8000)]),
      });
    } catch (error) {
      if (life.signal.aborted) throw error;
      throw new PermissionChangeError("permission_mode_unavailable");
    }
    const value: unknown = await response.json().catch(() => null);
    if (!response.ok) {
      const code =
        typeof value === "object" &&
        value !== null &&
        "code" in value &&
        typeof value.code === "string"
          ? value.code
          : "permission_mode_unavailable";
      const message =
        typeof value === "object" &&
        value !== null &&
        "message" in value &&
        typeof value.message === "string" &&
        value.message.length <= 160
          ? value.message
          : undefined;
      throw new PermissionChangeError(code, message);
    }
    await refresh();
    // The accepted action saved this mode. A delayed or failed refresh must not
    // report an older session mode as the result.
    return mode;
  }

  function start(commitExisting: boolean, permissionMode?: PermissionMode) {
    const status = preflight();
    if (status)
      return submit({
        action: "start",
        token: status.changes.token,
        commit_existing: commitExisting,
        permission_mode: permissionMode,
      });
  }
  function send(selection?: AgentSelection) {
    if (text().trim()) void submit({ action: "message", text: text(), selection });
  }
  void refresh();

  return {
    current,
    busy,
    issue,
    text,
    session,
    preflight,
    refresh,
    submit,
    start,
    send,
    setPermission,
  };
}
