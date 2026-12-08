import { Effect, Option } from "effect";
import type { Scope, Layer } from "effect";
import { McpSchema } from "effect/ai";
import type { Tool, Toolkit } from "effect/ai";

import type { McpWorkspaceKind } from "../mission/mission-service.ts";
import {
  describeKinds,
  McpInvocationContext,
  requireKind,
} from "./mcp-invocation-context.ts";
import type { McpInvocationContextShape } from "./mcp-invocation-context.ts";

/**
 * Access declarations for `/mcp` tools.
 *
 * Every tool must be bound to a `Declaration` before it can be registered, and
 * the only constructors are the intent builders below. A handler therefore
 * cannot reach an executor without first passing a role check, and a caller
 * cannot fabricate a declaration with a no-op prelude.
 */

/** JSON-RPC `-32001`: the caller's role may not use this tool. */
export const ACCESS_DENIED_ERROR_CODE = -32_001;

/** JSON-RPC `-32603`: the request arrived without a resolved invocation context. */
export const ACCESS_MISSING_CONTEXT_ERROR_CODE = -32_603;

export type McpToolAccessKind = "read" | "write";

/**
 * Nominal token proving a `Declaration` was built by this module. It is module
 * private, so the constructor cannot be replayed from anywhere else.
 */
const builtHere = Symbol("McpToolAccess.builtHere");

const accessDenied = (
  kind: McpWorkspaceKind,
  allowedKinds: readonly McpWorkspaceKind[]
): McpSchema.McpError =>
  new McpSchema.McpErrorBase({
    code: ACCESS_DENIED_ERROR_CODE,
    message: `tool is not available to a ${kind} workspace (requires ${describeKinds(allowedKinds)})`,
  });

const missingContext = (): McpSchema.McpError =>
  new McpSchema.McpErrorBase({
    code: ACCESS_MISSING_CONTEXT_ERROR_CODE,
    message:
      "McpInvocationContext is missing: /mcp calls must be scoped to a workspace before any tool runs",
  });

const preludeFor = (
  allowedKinds: readonly McpWorkspaceKind[]
): Effect.Effect<McpInvocationContextShape, McpSchema.McpError> => {
  const allows = requireKind(allowedKinds);
  return Effect.gen(function* prelude() {
    const context = yield* Effect.serviceOption(McpInvocationContext);
    if (Option.isNone(context)) {
      return yield* Effect.fail(missingContext());
    }
    if (!allows(context.value.kind)) {
      return yield* Effect.fail(accessDenied(context.value.kind, allowedKinds));
    }
    return context.value;
  });
};

/**
 * Declares who may run one tool and whether it mutates state.
 *
 * The constructor is private and guarded by `builtHere`; build declarations
 * with `reads`, `writesPlan`, `writesMission`, `writesWorker`, or `either`.
 */
export class Declaration {
  /** Workspace roles allowed to execute the tool. */
  readonly allowedKinds: readonly McpWorkspaceKind[];

  /** Whether the tool only reads state or also writes it. */
  readonly accessKind: McpToolAccessKind;

  /** Gate that runs before the tool handler; fails for a missing or wrong role. */
  readonly runPrelude: Effect.Effect<
    McpInvocationContextShape,
    McpSchema.McpError
  >;

  private constructor(
    proof: typeof builtHere,
    allowedKinds: readonly McpWorkspaceKind[],
    accessKind: McpToolAccessKind
  ) {
    if (proof !== builtHere) {
      throw new Error(
        "McpToolAccess.Declaration must be built by mcp-tool-access.ts"
      );
    }
    this.allowedKinds = allowedKinds;
    this.accessKind = accessKind;
    this.runPrelude = preludeFor(allowedKinds);
  }

  /**
   * Only the intent builders in this module call this.
   *
   * @internal
   */
  static readonly build = (
    allowedKinds: readonly McpWorkspaceKind[],
    accessKind: McpToolAccessKind
  ): Declaration =>
    new Declaration(builtHere, Object.freeze([...allowedKinds]), accessKind);
}

/** A tool usable by the listed roles, read-only. */
export const reads = (kinds: readonly McpWorkspaceKind[]): Declaration =>
  Declaration.build(kinds, "read");

/** Plan-only mutation: staging a Mission for user approval. */
export const writesPlan = (): Declaration =>
  Declaration.build(["plan"], "write");

/** Mission-only mutation: owning the Mission lifecycle and its worker DAG. */
export const writesMission = (): Declaration =>
  Declaration.build(["mission"], "write");

/** Worker-only mutation: reporting to the leader and completing the task. */
export const writesWorker = (): Declaration =>
  Declaration.build(["worker"], "write");

/**
 * A tool shared by several declarations: allowed roles are merged and the
 * mutation intent wins, so a shared writer is never advertised as a reader.
 */
export const either = (
  ...declarations: readonly Declaration[]
): Declaration => {
  const kinds: McpWorkspaceKind[] = [];
  let accessKind: McpToolAccessKind = "read";
  for (const declaration of declarations) {
    for (const kind of declaration.allowedKinds) {
      if (!kinds.includes(kind)) {
        kinds.push(kind);
      }
    }
    if (declaration.accessKind === "write") {
      accessKind = "write";
    }
  }
  return Declaration.build(kinds, accessKind);
};

/** A tool handler as `Toolkit` models it: decoded parameters plus call context. */
export type ToolHandler<Params, Success, Failure, Requirements> = (
  params: Params,
  context: Toolkit.HandlerContext<Tool.Any>
) => Effect.Effect<Success, Failure, Requirements>;

/**
 * Wraps `handler` so `declaration.runPrelude` runs first. A rejected role fails
 * before the handler's side effects, which is what makes the declaration
 * unskippable rather than advisory.
 */
export const guardHandler =
  <Params, Success, Failure, Requirements>(
    declaration: Declaration,
    handler: ToolHandler<Params, Success, Failure, Requirements>
  ): ToolHandler<Params, Success, Failure | McpSchema.McpError, Requirements> =>
  (params, context) =>
    declaration.runPrelude.pipe(Effect.flatMap(() => handler(params, context)));

/** Erased handler shape used while rebuilding the toolkit's handler record. */
type LooseHandler = (
  params: never,
  context: Toolkit.HandlerContext<Tool.Any>
) => Effect.Effect<unknown, unknown, unknown>;

const guardHandlers = <Tools extends Record<string, Tool.Any>>(
  toolkit: Toolkit.Toolkit<Tools>,
  declarations: { readonly [Name in keyof Tools]: Declaration },
  handlers: Toolkit.HandlersFrom<Tools>
): Toolkit.HandlersFrom<Tools> => {
  const loose = handlers as unknown as Record<string, LooseHandler>;
  const guarded = Object.entries(toolkit.tools).map(([name]) => [
    name,
    guardHandler(declarations[name as keyof Tools], loose[name]),
  ]);
  // The guard widens each handler's error channel with `McpSchema.McpError`,
  // which `Toolkit.HandlersFrom` cannot express, so the record is re-asserted.
  return Object.fromEntries(guarded) as unknown as Toolkit.HandlersFrom<Tools>;
};

/**
 * Builds the handler `Layer` for `toolkit`, binding every tool to its
 * declaration. Registration fails at compile time when a tool has no
 * declaration, so the access check cannot be forgotten.
 */
export const toToolkitLayer = <
  Tools extends Record<string, Tool.Any>,
  BuildError = never,
  BuildRequirements = never,
>(
  toolkit: Toolkit.Toolkit<Tools>,
  declarations: { readonly [Name in keyof Tools]: Declaration },
  buildHandlers:
    | Toolkit.HandlersFrom<Tools>
    | Effect.Effect<Toolkit.HandlersFrom<Tools>, BuildError, BuildRequirements>
): Layer.Layer<
  Tool.HandlersFor<Tools>,
  BuildError,
  Exclude<BuildRequirements, Scope.Scope>
> => {
  const build = Effect.isEffect(buildHandlers)
    ? (
        buildHandlers as Effect.Effect<
          Toolkit.HandlersFrom<Tools>,
          BuildError,
          BuildRequirements
        >
      ).pipe(
        Effect.map((handlers) => guardHandlers(toolkit, declarations, handlers))
      )
    : guardHandlers(toolkit, declarations, buildHandlers);
  return toolkit.toLayer(build);
};
