import type { PermissionMode } from "~/contracts/permission-mode";
import { setMissionPermissionMode, usePermissionControl } from "~/domains/chat/permission-control";

/**
 * The Mission-wide permission mode. The Mission detail carries the saved
 * choice; a legacy Mission without one falls back to the phase's old default.
 */
export function useMissionPermission(
  missionId: string,
  mode: () => PermissionMode | undefined,
  fallback: PermissionMode | (() => PermissionMode),
) {
  return usePermissionControl({
    mode,
    write: (next, signal) => setMissionPermissionMode(missionId, next, signal),
    fallback,
  });
}
