import * as store from "./store";
import type { ToolDescriptor } from "./store";
import { askTool } from "./registry/ask";
import { bashTool } from "./registry/bash";
import { editTool } from "./registry/edit";
import { findTool } from "./registry/find";
import { grepTool } from "./registry/grep";
import { readTool } from "./registry/read";
import { webfetchTool } from "./registry/webfetch";
import { websearchTool } from "./registry/websearch";
import { writeTool } from "./registry/write";

const ALL: ToolDescriptor[] = [
  readTool,
  writeTool,
  editTool,
  bashTool,
  grepTool,
  findTool,
  webfetchTool,
  websearchTool,
  askTool,
];

let initialized = false;

/** Register every tool descriptor. Idempotent. */
export function ensureToolsRegistered(): void {
  if (initialized) return;
  initialized = true;
  for (const descriptor of ALL) store.registerTool(descriptor);
}

/** Clear + reset the init flag so the next access re-registers (test infra). */
export function resetToolRegistry(): void {
  store.clearToolRegistry();
  initialized = false;
}

// Public lookups auto-init on first use, so consumers/tests never think about order.
export function getToolDescriptor(name: string): ToolDescriptor {
  ensureToolsRegistered();
  return store.getToolDescriptor(name);
}

export function normalizeToolName(raw: string | undefined): string {
  ensureToolsRegistered();
  return store.normalizeToolName(raw);
}

export function isExploreTool(name: string): boolean {
  ensureToolsRegistered();
  return store.isExploreTool(name);
}

export type { ToolDescriptor, ToolIconCmp, ToolPartData } from "./store";
export { TOOL_ICON_CLASS } from "./store";
export { toToolPartData } from "./shared";
