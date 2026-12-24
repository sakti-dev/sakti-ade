import { cleanup, effect, signal, untracked } from "nsh";
import { isPermissionMode, type PermissionMode } from "~/contracts/permission-mode";
import { hostOrigin } from "~/shared/host/host-connection";

/**
 * The composer's permission picker state.
 *
 * `mode` is the mode the Host has confirmed and is the only value that can be
 * checkmarked. `pendingMode` is the latest choice waiting for confirmation, and
 * `issue` explains a refused or unconfirmed change.
 */
export type PermissionControl = {
  mode: PermissionMode;
  pendingMode?: PermissionMode;
  issue?: string;
  onChange?: (mode: PermissionMode) => void;
};

export const permissionLabel: Record<PermissionMode, string> = {
  ask_for_approval: "Ask for approval",
  accept_edits: "Accept edits",
  full_access: "Full access",
};

const issues: Record<string, string> = {
  invalid_request: "The Host rejected this permission change.",
  mission_not_found: "This Mission is no longer available.",
  mission_not_in_phase: "Permissions can’t change in this Mission phase.",
  permission_mode_unavailable: "The Host could not save the permission change.",
  stale_attempt: "This Onboarding turn changed. Try the change again.",
  store_unavailable: "The Host could not save the change. Try again.",
  worker_unavailable: "This Worker cannot change the Mission permission mode.",
};

export class PermissionChangeError extends Error {
  constructor(
    readonly code: string,
    message?: string,
  ) {
    super(message ?? code);
  }
}

function object(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function failure(value: unknown) {
  const code =
    object(value) && typeof value.code === "string" ? value.code : "permission_mode_unavailable";
  const message =
    object(value) && typeof value.message === "string" && value.message.length <= 160
      ? value.message
      : undefined;
  return new PermissionChangeError(code, message);
}

export function permissionIssueText(error: unknown) {
  if (error instanceof PermissionChangeError) {
    const known = issues[error.code];
    if (known) return known;
    if (error.message !== error.code && /^[A-Z]/.test(error.message)) return error.message;
  }
  return "Could not change permissions. Check the Host connection and try again.";
}

async function write(path: string, mode: PermissionMode, signal: AbortSignal) {
  let response: Response;
  try {
    response = await fetch(hostOrigin + path, {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ permission_mode: mode }),
      cache: "no-store",
      redirect: "error",
      signal: AbortSignal.any([signal, AbortSignal.timeout(8000)]),
    });
  } catch (error) {
    if (signal.aborted) throw error;
    throw new PermissionChangeError("permission_mode_unavailable");
  }
  const value: unknown = await response.json().catch(() => null);
  if (!response.ok) throw failure(value);
  if (!object(value) || !isPermissionMode(value.permission_mode))
    throw new PermissionChangeError("permission_mode_unavailable");
  return value.permission_mode;
}

export function setMissionPermissionMode(
  missionId: string,
  mode: PermissionMode,
  signal: AbortSignal,
) {
  return write("/v1/missions/" + encodeURIComponent(missionId) + "/permission-mode", mode, signal);
}

export function setPlanPermissionMode(mode: PermissionMode, signal: AbortSignal) {
  return write("/v1/plan/permission-mode", mode, signal);
}

export async function loadPlanPermissionMode(signal: AbortSignal) {
  const response = await fetch(hostOrigin + "/v1/plan/permission-mode", {
    cache: "no-store",
    redirect: "error",
    signal: AbortSignal.any([signal, AbortSignal.timeout(5000)]),
  });
  const value: unknown = await response.json().catch(() => null);
  if (!response.ok || !object(value) || !isPermissionMode(value.permission_mode))
    throw new PermissionChangeError("permission_mode_unavailable");
  return value.permission_mode;
}

export type PermissionSource = {
  /** The Host-confirmed mode from the latest Mission, session or Plan read. */
  mode: () => PermissionMode | undefined;
  /** Saves the choice and returns the mode the Host confirmed. */
  write?: (mode: PermissionMode, signal: AbortSignal) => Promise<PermissionMode>;
  /** Used when the Host has no saved choice for a legacy Mission. */
  fallback?: PermissionMode | (() => PermissionMode);
  /** Whether the Host still accepts changes for this surface. */
  enabled?: () => boolean;
};

/**
 * Tracks the applied and requested permission mode for a composer.
 *
 * The picker always accepts another choice while a write is in flight: the
 * latest choice is kept as pending and written once the earlier one settles.
 * Only the Host's response becomes the checkmarked mode.
 */
export function usePermissionControl(source: PermissionSource) {
  const override = signal<PermissionMode | null>(null);
  const pending = signal<PermissionMode | null>(null);
  const issue = signal("");
  const owner = new AbortController();
  let writing = false;
  let queued: PermissionMode | null = null;
  let awaiting: PermissionMode | null = null;
  let lastCanonical: PermissionMode | undefined;
  cleanup(() => owner.abort());

  const mode = () =>
    override() ??
    source.mode() ??
    (typeof source.fallback === "function" ? source.fallback() : source.fallback) ??
    "accept_edits";
  const pendingMode = () => pending() ?? undefined;

  async function drain() {
    writing = true;
    try {
      while (queued && source.write && !owner.signal.aborted) {
        const target = queued;
        try {
          const applied = await source.write(target, owner.signal);
          if (owner.signal.aborted) return;
          override.set(applied);
          awaiting = applied;
          if (queued === target) queued = null;
          if (pending() === target) pending.set(queued);
          if (!queued) issue.set("");
        } catch (error) {
          if (owner.signal.aborted) return;
          // A newer choice already superseded this one: write it instead.
          if (queued && queued !== target) {
            pending.set(queued);
            continue;
          }
          queued = null;
          pending.set(null);
          issue.set(permissionIssueText(error));
          return;
        }
      }
    } finally {
      writing = false;
    }
  }

  function change(next: PermissionMode) {
    if (!source.write || (source.enabled && !source.enabled())) return;
    if (next === mode() && !pending()) return;
    issue.set("");
    queued = next;
    pending.set(next);
    if (!writing) void drain();
  }

  effect(() => {
    const canonical = source.mode();
    untracked(() => {
      if (canonical === undefined) return;
      const prior = lastCanonical;
      lastCanonical = canonical;
      if (awaiting === null) return;
      // A confirmed mode stays until the read catches up. A previous snapshot
      // read (prior undefined, or the same value again) must not erase it.
      if (canonical === awaiting) {
        awaiting = null;
        override.set(null);
      } else if (prior !== undefined && canonical !== prior) {
        awaiting = null;
        override.set(null);
      }
    });
  });

  return {
    mode,
    pendingMode,
    issue,
    change,
    control: (): PermissionControl => ({
      mode: mode(),
      ...(pendingMode() ? { pendingMode: pendingMode() } : {}),
      ...(issue() ? { issue: issue() } : {}),
      onChange: source.write && (!source.enabled || source.enabled()) ? change : undefined,
    }),
  };
}
