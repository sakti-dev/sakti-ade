import { Context } from "effect";

import type { McpWorkspaceKind } from "../mission/mission-service.ts";

/**
 * Per-request identity of an `/mcp` caller.
 *
 * `McpServer.middleware` resolves it once per HTTP request from the Sakti token
 * and workspace headers, then provides it downstream so tool declarations can
 * reject a call before it reaches any executor.
 */

export type { McpWorkspaceKind } from "../mission/mission-service.ts";

/** How the toolkit surface is advertised to the connected harness. */
export type McpToolExposureMode = "full" | "deferred" | "deferred-proxy";

/** Optional per-request ceiling derived from the workspace permission mode. */
export type McpToolModeLimit =
  | "approval-required"
  | "auto-accept-edits"
  | "auto"
  | "full-access";

export interface McpInvocationContextShape {
  /** Workspace the request is scoped to; every tool acts on this workspace. */
  readonly workspaceId: string;
  /** Role that scopes the advertised tool surface. */
  readonly kind: McpWorkspaceKind;
  /** Which exposure strategy the harness negotiated. */
  readonly exposureMode: McpToolExposureMode;
  /** Mode ceiling the caller may not exceed, when the transport supplied one. */
  readonly modeLimit?: McpToolModeLimit | undefined;
}

export class McpInvocationContext extends Context.Service<
  McpInvocationContext,
  McpInvocationContextShape
>()("@sakti/McpInvocationContext") {}

/** Runtime guard for the MCP role vocabulary. */
export const isMcpWorkspaceKind = (value: string): value is McpWorkspaceKind =>
  value === "plan" || value === "mission" || value === "worker";

/**
 * Narrows an untrusted workspace-kind string to a `McpWorkspaceKind`.
 *
 * Throws for anything outside the role vocabulary, which only happens when a
 * caller is misconfigured rather than when a tool call is malformed.
 */
export const resolveWorkspaceKind = (value: string): McpWorkspaceKind => {
  if (!isMcpWorkspaceKind(value)) {
    throw new Error(`Unknown MCP workspace kind: ${value}`);
  }
  return value;
};

/**
 * Curried role predicate shared by every access declaration prelude:
 * `requireKind(["plan"])(ctx.kind)` is `true` only for a Plan invocation.
 */
export const requireKind =
  (allowed: readonly McpWorkspaceKind[]) =>
  (kind: McpWorkspaceKind): boolean =>
    allowed.includes(kind);

/** True when `ctx` may use a tool declared for `allowed`. */
export const isAllowedKind = (
  ctx: McpInvocationContextShape,
  allowed: readonly McpWorkspaceKind[]
): boolean => allowed.includes(ctx.kind);

/** Human-readable role list used in rejection messages. */
export const describeKinds = (kinds: readonly McpWorkspaceKind[]): string =>
  kinds.join(" | ");
