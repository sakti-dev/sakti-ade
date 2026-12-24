import { cleanup, signal } from "nsh";
import type { PermissionMode } from "~/contracts/permission-mode";
import {
  loadPlanPermissionMode,
  setPlanPermissionMode,
  usePermissionControl,
} from "~/domains/chat/permission-control";

/**
 * Captain keeps the durable permission preference used for new Missions. The
 * Host stores it; the picker never applies it to the current Captain turn.
 */
export function usePlanPermission() {
  const stored = signal<PermissionMode | null>(null);
  const owner = new AbortController();
  cleanup(() => owner.abort());
  void loadPlanPermissionMode(owner.signal)
    .then((mode) => {
      if (!owner.signal.aborted) stored.set(mode);
    })
    .catch(() => {});
  return usePermissionControl({
    mode: () => stored() ?? undefined,
    write: (mode, signal) => setPlanPermissionMode(mode, signal),
    fallback: "accept_edits",
  });
}
