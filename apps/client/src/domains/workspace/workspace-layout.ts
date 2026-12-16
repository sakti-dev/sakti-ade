import { windowSize } from "nsh";

export const railInset = 6;
export const railWidth = 44;
export const railColumnWidth = railWidth + 2 * railInset;
export const workspacePaneRadius = 11;
export const inboxInset = 10;

export function workspaceSidebarWidth() {
  return Math.min(305, Math.max(218, windowSize().width * 0.21));
}
