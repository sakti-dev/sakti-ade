export type PermissionMode = "ask_for_approval" | "accept_edits" | "full_access";

export type PermissionControl = {
  mode: PermissionMode;
  onChange?: (mode: PermissionMode) => void;
};

export function isPermissionMode(value: unknown): value is PermissionMode {
  return value === "ask_for_approval" || value === "accept_edits" || value === "full_access";
}
