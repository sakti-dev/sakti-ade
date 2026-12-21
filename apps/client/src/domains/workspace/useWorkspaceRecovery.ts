import { cleanup, effect, signal, Storage, untracked } from "nsh";
import type {
  RecoveryItem,
  RecoveryResult,
  RecoveryTarget,
  ResumeAll,
} from "~/contracts/workspace-recovery";
import { bytes, record, uuid } from "~/domains/mission/wire";
import { hostOrigin } from "~/shared/host/host-connection";
import type { ConversationLink } from "~/domains/captain/hooks/useCaptainConversation";

const url = hostOrigin + "/v1/workspace/recovery";
const pendingKey = "sakti.workspace.recovery.v1." + hostOrigin;
const pollMs = 5000;
const maxRequestBytes = 32 * 1024;
const nonempty = (value: unknown): value is string => typeof value === "string" && !!value.trim();
const byMission = (a: RecoveryTarget, b: RecoveryTarget) =>
  a.mission_id < b.mission_id ? -1 : a.mission_id > b.mission_id ? 1 : 0;
const unique = (rows: RecoveryTarget[]) =>
  new Set(rows.map((row) => row.mission_id)).size === rows.length;

function reason(value: unknown, required: boolean): string | null {
  if (required && nonempty(value)) return value;
  if (value === null && !required) return null;
  throw new Error("Invalid recovery reason");
}

function knownScope(value: unknown): value is RecoveryTarget["scope"] {
  return (
    value === "onboarding" ||
    value === "captain" ||
    value === "leader" ||
    value === "worker" ||
    value === "verify" ||
    value === "subagent" ||
    value === "assessment"
  );
}

function target(row: Record<string, unknown>): RecoveryTarget {
  if (!knownScope(row.scope) || !uuid(row.mission_id) || !uuid(row.attempt_id))
    throw new Error("Invalid recovery target");
  return { scope: row.scope, mission_id: row.mission_id, attempt_id: row.attempt_id };
}

function items(body: unknown): RecoveryItem[] {
  if (!record(body) || !Array.isArray(body.items)) throw new Error("Invalid recovery list");
  const known: RecoveryItem[] = [];
  const seen = new Set<string>();
  for (const row of body.items) {
    if (!record(row) || !nonempty(row.scope)) throw new Error("Invalid recovery scope");
    if (uuid(row.mission_id)) {
      if (seen.has(row.mission_id)) throw new Error("Duplicate recovery target");
      seen.add(row.mission_id);
    }
    if (!knownScope(row.scope)) continue; // Not our authority, even if marked resumable.
    if (!nonempty(row.title) || (row.state !== "resumable" && row.state !== "blocked"))
      throw new Error("Invalid recovery item");
    known.push({
      ...target(row),
      title: row.title,
      state: row.state,
      reason: reason(row.reason, row.state === "blocked"),
    });
  }
  return known.sort(byMission);
}

function parseEnvelope(raw: string): ResumeAll {
  if (bytes(raw) > maxRequestBytes) throw new Error("Oversized saved request");
  const body: unknown = JSON.parse(raw);
  if (
    !record(body) ||
    Object.keys(body).length !== 2 ||
    !uuid(body.request_id) ||
    !Array.isArray(body.items) ||
    !body.items.length
  )
    throw new Error("Invalid saved request");
  const rows = body.items.map((row: unknown) => {
    if (!record(row) || Object.keys(row).length !== 3) throw new Error("Invalid saved target");
    return target(row);
  });
  if (!unique(rows)) throw new Error("Duplicate saved Mission");
  return { request_id: body.request_id, items: rows };
}

function results(body: unknown, request: ResumeAll): RecoveryResult[] {
  if (
    !record(body) ||
    body.request_id !== request.request_id ||
    !Array.isArray(body.results) ||
    body.results.length !== request.items.length
  )
    throw new Error("Mismatched recovery receipt");
  const expected = [...request.items].sort(byMission);
  return body.results.map((row: unknown, index: number) => {
    if (!record(row)) throw new Error("Invalid result");
    const id = target(row);
    if (
      id.scope !== expected[index].scope ||
      id.mission_id !== expected[index].mission_id ||
      id.attempt_id !== expected[index].attempt_id ||
      (row.outcome !== "resumed" && row.outcome !== "stale" && row.outcome !== "blocked")
    )
      throw new Error("Invalid result for submitted target");
    return { ...id, outcome: row.outcome, reason: reason(row.reason, row.outcome !== "resumed") };
  });
}

// Keep existing Mission captions; child IDs are opaque and never imply navigation.
export function recoveryFallback(row: RecoveryTarget): string {
  if (row.scope === "onboarding" || row.scope === "leader") return "Mission " + row.mission_id;
  if (row.scope === "captain") return "Captain";
  return row.mission_id;
}

export function recoveryLabel(row: RecoveryTarget, title: string): string {
  switch (row.scope) {
    case "worker":
      return "Worker · " + title;
    case "verify":
      return "Verify · " + title;
    case "subagent":
      return "Subagent · " + title;
    case "assessment":
      return "Assessment · " + title;
    default:
      return title;
  }
}

export function useWorkspaceRecovery(link: () => ConversationLink, preview: boolean) {
  const rows = signal<RecoveryItem[]>([]);
  const lastResults = signal<(RecoveryResult & { title: string })[]>([]);
  const dismissed = signal(false);
  const sending = signal(false);
  const fresh = signal(false);
  const available = signal(false);
  const pending = signal<ResumeAll | null>(null);
  const message = signal("");
  let frozen = "";
  const owner = new AbortController();
  let reading: AbortController | undefined;
  let timer: ReturnType<typeof setTimeout> | undefined;

  function cancelRead() {
    clearTimeout(timer);
    const abandoned = reading;
    reading = undefined;
    abandoned?.abort();
  }

  async function refresh() {
    if (preview || owner.signal.aborted || reading || sending()) return;
    clearTimeout(timer);
    const ticket = new AbortController();
    reading = ticket;
    try {
      const response = await fetch(url, {
        cache: "no-store",
        redirect: "error",
        signal: AbortSignal.any([ticket.signal, AbortSignal.timeout(5000)]),
      });
      if (response.status !== 200) throw new Error("Recovery unavailable");
      const next = items(await response.json());
      if (reading !== ticket) return;
      rows.set(next);
      fresh.set(true);
    } catch {
      if (reading === ticket) fresh.set(false); // Preserve the last confirmed rows.
    } finally {
      if (reading === ticket) {
        reading = undefined;
        timer = setTimeout(() => void refresh(), pollMs);
      }
    }
  }

  async function restore() {
    try {
      const saved = await Storage.getItem(pendingKey);
      if (owner.signal.aborted) return;
      if (saved) {
        const request = parseEnvelope(saved);
        frozen = saved;
        pending.set(request);
        message.set("Recovery is unconfirmed. Retry the original request to get its result.");
      }
      available.set(true);
    } catch {
      if (!owner.signal.aborted)
        message.set(
          "Cannot read the saved recovery request. Recovery is disabled to prevent a duplicate.",
        );
    }
  }

  if (!preview) {
    void restore();
    void refresh();
  }
  let previous = link();
  effect(() => {
    const current = link();
    if (current === "online" && previous === "reconnecting") {
      untracked(() => {
        cancelRead();
        void refresh();
      });
    }
    previous = current;
  });
  cleanup(() => {
    owner.abort();
    cancelRead();
  });

  const eligible = () => rows().filter((row) => row.state === "resumable");
  const canSubmit = () =>
    available() && !sending() && (!!pending() || (fresh() && eligible().length > 0));

  // Only the explicit button calls this. Write ahead of dispatch, never infer receipt from GET.
  async function submit() {
    if (owner.signal.aborted || !canSubmit()) return;
    const replay = pending();
    const observed = eligible();
    sending.set(true);
    cancelRead();
    fresh.set(false);
    let definitive = false;
    try {
      const request = replay ?? {
        request_id: crypto.randomUUID(),
        items: observed.map(({ scope, mission_id, attempt_id }) => ({
          scope,
          mission_id,
          attempt_id,
        })),
      };
      if (!replay) {
        const raw = JSON.stringify(request);
        if (bytes(raw) > maxRequestBytes) {
          message.set(
            "The full recovery request exceeds the Host’s 32 KiB limit. Nothing was sent.",
          );
          return; // Never silently drop targets or create multiple differently authorized receipts.
        }
        await Storage.setItem(pendingKey, raw);
        if (owner.signal.aborted) return;
        frozen = raw;
        pending.set(request);
        lastResults.set([]);
      }
      message.set("");
      const response = await fetch(url + "/resume-all", {
        method: "POST",
        headers: { "content-type": "application/json" },
        cache: "no-store",
        redirect: "error",
        body: frozen,
        signal: AbortSignal.any([owner.signal, AbortSignal.timeout(10000)]),
      });
      const body: unknown = await response.json();
      if (owner.signal.aborted) return;
      if (response.status === 200) {
        const matched = results(body, request);
        const names = new Map(
          rows().map((row) => [row.scope + "/" + row.mission_id + "/" + row.attempt_id, row.title]),
        );
        lastResults.set(
          matched.map((row) => ({
            ...row,
            title:
              names.get(row.scope + "/" + row.mission_id + "/" + row.attempt_id) ??
              recoveryFallback(row),
          })),
        );
      } else if (
        (response.status === 400 || response.status === 409) &&
        record(body) &&
        nonempty(body.message)
      ) {
        message.set(body.message);
      } else if (response.status === 503 && record(body) && nonempty(body.message)) {
        message.set("Recovery is unconfirmed: " + body.message + " Retry the original request.");
        return;
      } else {
        throw new Error("Unconfirmed request");
      }
      definitive = true;
      await Storage.setItem(pendingKey, "");
      if (owner.signal.aborted) return;
      frozen = "";
      pending.set(null);
    } catch {
      if (!owner.signal.aborted) {
        if (definitive)
          message.set(
            "Host replied, but the saved request could not be cleared. Retry the same request.",
          );
        else if (pending())
          message.set("Recovery is unconfirmed. Retry the original request to get its result.");
        else message.set("Could not save the recovery request. Nothing was sent.");
      }
    } finally {
      if (!owner.signal.aborted) {
        sending.set(false);
        void refresh();
      }
    }
  }

  const outstanding = () => !!pending() || rows().length > 0;
  return {
    rows,
    lastResults,
    dismissed,
    sending,
    fresh,
    pending,
    message,
    eligible,
    canSubmit,
    submit,
    visible: () => outstanding() || (!dismissed() && (!!message() || lastResults().length > 0)),
  };
}
