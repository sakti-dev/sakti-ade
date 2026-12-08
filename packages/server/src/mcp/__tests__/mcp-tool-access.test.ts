import type { Layer } from "effect";
import { Effect, Exit, Result, Schema, Stream } from "effect";
import { Tool, Toolkit } from "effect/ai";
import { describe, expect, it } from "vite-plus/test";

import type { McpWorkspaceKind } from "../../mission/mission-service.ts";
import { toAdvertisedJsonSchema } from "../advertised-json-schema.ts";
import type { AdvertisedJsonSchema } from "../advertised-json-schema.ts";
import { McpInvocationContext } from "../mcp-invocation-context.ts";
import type { McpInvocationContextShape } from "../mcp-invocation-context.ts";
import {
  ACCESS_DENIED_ERROR_CODE,
  ACCESS_MISSING_CONTEXT_ERROR_CODE,
  either,
  guardHandler,
  reads,
  toToolkitLayer,
  writesMission,
  writesPlan,
  writesWorker,
} from "../mcp-tool-access.ts";
import type { Declaration } from "../mcp-tool-access.ts";

const contextFor = (kind: McpWorkspaceKind): McpInvocationContextShape => ({
  exposureMode: "full",
  kind,
  workspaceId: `ws-${kind}`,
});

/** Narrowing guard so tool failures can be inspected without trusting the type. */
const isTaggedError = (
  value: unknown
): value is { readonly code: number; readonly message: string } =>
  typeof value === "object" &&
  value !== null &&
  typeof (value as { readonly code?: unknown }).code === "number" &&
  typeof (value as { readonly message?: unknown }).message === "string";

/** Runs a prelude to completion, providing the context only when the test has one. */
const runPrelude = (
  declaration: Declaration,
  context?: McpInvocationContextShape
): Promise<
  Result.Result<
    McpInvocationContextShape,
    { readonly code: number; readonly message: string }
  >
> => {
  const program = Effect.result(declaration.runPrelude);
  return Effect.runPromise(
    context === undefined
      ? program
      : Effect.provideService(program, McpInvocationContext, context)
  );
};

interface ExecutorCalls {
  readonly completeTask: number;
  readonly createMission: number;
  readonly listMissions: number;
  readonly transitionMission: number;
}

const roleToolkit = Toolkit.make(
  Tool.make("create_mission", {
    description: "Stage a Mission for approval.",
    parameters: Schema.Struct({ goal: Schema.String }),
    success: Schema.Unknown,
  }),
  Tool.make("list_missions", {
    description: "List Missions for this project.",
    parameters: Schema.Struct({}),
    success: Schema.Unknown,
  }),
  Tool.make("transition_mission", {
    description: "Drive a Mission state transition.",
    parameters: Schema.Struct({ missionId: Schema.String }),
    success: Schema.Unknown,
  }),
  Tool.make("complete_task", {
    description: "Report a finished worker task.",
    parameters: Schema.Struct({ summary: Schema.String }),
    success: Schema.Unknown,
  })
);

type RoleToolName =
  | "complete_task"
  | "create_mission"
  | "list_missions"
  | "transition_mission";

type RoleToolkitLayer = Layer.Layer<
  Tool.HandlersFor<typeof roleToolkit.tools>,
  never,
  never
>;

interface Harness {
  readonly calls: () => ExecutorCalls;
  readonly layer: RoleToolkitLayer;
}

/** Toolkit wired exactly like production: declarations plus executors. */
const makeHarness = (): Harness => {
  let calls: ExecutorCalls = {
    completeTask: 0,
    createMission: 0,
    listMissions: 0,
    transitionMission: 0,
  };
  const bump = (key: keyof ExecutorCalls): void => {
    calls = { ...calls, [key]: calls[key] + 1 };
  };

  const layer = toToolkitLayer(
    roleToolkit,
    {
      complete_task: writesWorker(),
      create_mission: writesPlan(),
      list_missions: reads(["plan"]),
      transition_mission: writesMission(),
    },
    {
      complete_task: ({ summary }) =>
        Effect.sync(() => {
          bump("completeTask");
          return { summary };
        }),
      create_mission: ({ goal }) =>
        Effect.sync(() => {
          bump("createMission");
          return { goal };
        }),
      list_missions: () =>
        Effect.sync(() => {
          bump("listMissions");
          return { missions: [] };
        }),
      transition_mission: ({ missionId }) =>
        Effect.sync(() => {
          bump("transitionMission");
          return { missionId };
        }),
    }
  );

  return { calls: () => calls, layer };
};

interface CallOutcome {
  /** Error code reported by the tool call, when the call failed with a typed error. */
  readonly code: number | null;
  readonly message: string | null;
  readonly ok: boolean;
}

/**
 * Runs one `tools/call` through the built toolkit. Parameter decoding failures
 * surface as defects, so they are reported with `code: null` and `ok: false`
 * instead of failing the test run.
 */
const handleCall = async (
  layer: RoleToolkitLayer,
  name: RoleToolName,
  params: Schema.Json,
  context?: McpInvocationContextShape
): Promise<CallOutcome> => {
  const executable = await Effect.runPromise(
    Effect.provide(roleToolkit, layer)
  );
  const handle = executable.handle(name, params);
  const scoped =
    context === undefined
      ? handle
      : Effect.provideService(handle, McpInvocationContext, context);
  const opened = await Effect.runPromise(Effect.exit(scoped));
  if (Exit.isFailure(opened)) {
    return {
      code: null,
      message: "the tool call failed before producing a result",
      ok: false,
    };
  }

  const collected = await Effect.runPromise(
    Effect.result(Stream.runCollect(opened.value))
  );
  if (Result.isFailure(collected)) {
    if (isTaggedError(collected.failure)) {
      return {
        code: collected.failure.code,
        message: collected.failure.message,
        ok: false,
      };
    }
    return { code: null, message: "unexpected tool failure", ok: false };
  }
  return { code: null, message: null, ok: true };
};

describe("McpToolAccess.Declaration", () => {
  it("declares reads for the listed roles without mutation intent", () => {
    const declaration = reads(["plan", "mission"]);
    expect(declaration.accessKind).toBe("read");
    expect(declaration.allowedKinds).toEqual(["plan", "mission"]);
  });

  it("accepts only the role that a write declaration locks to", async () => {
    const cases: readonly {
      readonly allowed: McpWorkspaceKind;
      readonly builder: () => Declaration;
      readonly denied: readonly McpWorkspaceKind[];
    }[] = [
      { allowed: "plan", builder: writesPlan, denied: ["mission", "worker"] },
      {
        allowed: "mission",
        builder: writesMission,
        denied: ["plan", "worker"],
      },
      { allowed: "worker", builder: writesWorker, denied: ["plan", "mission"] },
    ];

    const outcomes = await Promise.all(
      cases.map(async (testCase) => {
        const declaration = testCase.builder();
        const allowed = await runPrelude(
          declaration,
          contextFor(testCase.allowed)
        );
        const denied = await Promise.all(
          testCase.denied.map((kind) =>
            runPrelude(declaration, contextFor(kind))
          )
        );
        return { allowed, declaration, denied, testCase };
      })
    );

    for (const { allowed, declaration, denied, testCase } of outcomes) {
      expect(declaration.accessKind).toBe("write");
      expect(declaration.allowedKinds).toEqual([testCase.allowed]);
      expect(allowed._tag).toBe("Success");

      for (const [index, deniedKind] of testCase.denied.entries()) {
        const rejection = denied[index];
        expect(rejection?._tag).toBe("Failure");
        if (rejection?._tag !== "Failure") {
          throw new Error(
            `expected ${testCase.allowed} write access to reject ${deniedKind}`
          );
        }
        expect(rejection.failure.code).toBe(ACCESS_DENIED_ERROR_CODE);
        expect(rejection.failure.message).toContain(deniedKind);
        expect(rejection.failure.message).toContain(testCase.allowed);
      }
    }
  });

  it("fails with an internal error when no invocation context was resolved", async () => {
    const denied = await runPrelude(writesMission());
    expect(denied._tag).toBe("Failure");
    if (denied._tag !== "Failure") {
      throw new Error("expected a missing invocation context to be rejected");
    }
    expect(denied.failure.code).toBe(ACCESS_MISSING_CONTEXT_ERROR_CODE);
    expect(denied.failure.message).toContain("McpInvocationContext");
  });

  it("merges roles through `either` and keeps the write intent", async () => {
    const declaration = either(reads(["plan"]), writesMission());
    expect(declaration.accessKind).toBe("write");
    expect(declaration.allowedKinds).toEqual(["plan", "mission"]);

    const plan = await runPrelude(declaration, contextFor("plan"));
    const mission = await runPrelude(declaration, contextFor("mission"));
    const worker = await runPrelude(declaration, contextFor("worker"));
    expect(plan._tag).toBe("Success");
    expect(mission._tag).toBe("Success");
    expect(worker._tag).toBe("Failure");
  });
});

describe("McpToolAccess.guardHandler", () => {
  const handlerContext = {
    modelOutput: () => Effect.void,
    preliminary: () => Effect.void,
  };

  it("runs the prelude before the handler for an allowed role", async () => {
    let runs = 0;
    const guarded = guardHandler(writesMission(), () =>
      Effect.sync(() => {
        runs += 1;
        return { ok: true };
      })
    );

    const value = await Effect.runPromise(
      Effect.provideService(
        guarded({}, handlerContext),
        McpInvocationContext,
        contextFor("mission")
      )
    );
    expect(value).toEqual({ ok: true });
    expect(runs).toBe(1);
  });

  it("never reaches the handler for a rejected role", async () => {
    let runs = 0;
    const guarded = guardHandler(writesMission(), () =>
      Effect.sync(() => {
        runs += 1;
        return { ok: true };
      })
    );

    const outcome = await Effect.runPromise(
      Effect.provideService(
        Effect.result(guarded({}, handlerContext)),
        McpInvocationContext,
        contextFor("plan")
      )
    );
    expect(outcome._tag).toBe("Failure");
    expect(runs).toBe(0);
  });
});

describe("McpToolAccess.toToolkitLayer", () => {
  it("registers every declared tool on the built toolkit", async () => {
    const harness = makeHarness();
    const executable = await Effect.runPromise(
      Effect.provide(roleToolkit, harness.layer)
    );
    const names = Object.keys(executable.tools);
    expect(names).toHaveLength(4);
    for (const name of [
      "complete_task",
      "create_mission",
      "list_missions",
      "transition_mission",
    ]) {
      expect(names).toContain(name);
    }
  });

  it("routes each tool to its executor for the matching role", async () => {
    const cases: readonly {
      readonly counter: keyof ExecutorCalls;
      readonly kind: McpWorkspaceKind;
      readonly name: RoleToolName;
      readonly params: Schema.Json;
    }[] = [
      {
        counter: "createMission",
        kind: "plan",
        name: "create_mission",
        params: { goal: "ship" },
      },
      {
        counter: "listMissions",
        kind: "plan",
        name: "list_missions",
        params: {},
      },
      {
        counter: "transitionMission",
        kind: "mission",
        name: "transition_mission",
        params: { missionId: "m-1" },
      },
      {
        counter: "completeTask",
        kind: "worker",
        name: "complete_task",
        params: { summary: "done" },
      },
    ];

    const results = await Promise.all(
      cases.map(async (testCase) => {
        const harness = makeHarness();
        const outcome = await handleCall(
          harness.layer,
          testCase.name,
          testCase.params,
          contextFor(testCase.kind)
        );
        return { calls: harness.calls(), outcome, testCase };
      })
    );

    for (const { calls, outcome, testCase } of results) {
      expect(outcome.ok).toBe(true);
      expect(calls[testCase.counter]).toBe(1);
    }
  });

  it("rejects cross-role calls before any executor runs", async () => {
    const cases: readonly {
      readonly denied: readonly McpWorkspaceKind[];
      readonly name: RoleToolName;
      readonly params: Schema.Json;
    }[] = [
      {
        denied: ["mission", "worker"],
        name: "create_mission",
        params: { goal: "ship" },
      },
      { denied: ["mission", "worker"], name: "list_missions", params: {} },
      {
        denied: ["plan", "worker"],
        name: "transition_mission",
        params: { missionId: "m-1" },
      },
      {
        denied: ["plan", "mission"],
        name: "complete_task",
        params: { summary: "done" },
      },
    ];

    const results = await Promise.all(
      cases.flatMap((testCase) =>
        testCase.denied.map(async (kind) => {
          const harness = makeHarness();
          const outcome = await handleCall(
            harness.layer,
            testCase.name,
            testCase.params,
            contextFor(kind)
          );
          return { calls: harness.calls(), kind, outcome };
        })
      )
    );

    for (const { calls, kind, outcome } of results) {
      expect(outcome.ok).toBe(false);
      expect(outcome.code).toBe(ACCESS_DENIED_ERROR_CODE);
      expect(outcome.message).toContain(kind);
      expect(calls).toEqual({
        completeTask: 0,
        createMission: 0,
        listMissions: 0,
        transitionMission: 0,
      });
    }
  });

  it("rejects the call when the invocation context is missing", async () => {
    const harness = makeHarness();
    const outcome = await handleCall(harness.layer, "transition_mission", {
      missionId: "m-1",
    });
    expect(outcome.ok).toBe(false);
    expect(outcome.code).toBe(ACCESS_MISSING_CONTEXT_ERROR_CODE);
    expect(harness.calls().transitionMission).toBe(0);
  });

  it("rejects malformed parameters before the guarded handler runs", async () => {
    const harness = makeHarness();
    const outcome = await handleCall(
      harness.layer,
      "transition_mission",
      {},
      contextFor("mission")
    );
    expect(outcome.ok).toBe(false);
    expect(harness.calls().transitionMission).toBe(0);
  });
});

const isSchemaRecord = (value: unknown): value is AdvertisedJsonSchema =>
  typeof value === "object" && value !== null && !Array.isArray(value);

const isSchemaMap = (key: string): boolean =>
  key === "properties" || key === "$defs" || key === "definitions";

/** Walks a JSON Schema tree, collecting every keyword present. */
const collectKeywords = (
  schema: AdvertisedJsonSchema,
  keys = new Set<string>()
): Set<string> => {
  for (const [key, value] of Object.entries(schema)) {
    keys.add(key);
    if (isSchemaMap(key) && isSchemaRecord(value)) {
      for (const nested of Object.values(value)) {
        if (isSchemaRecord(nested)) {
          collectKeywords(nested, keys);
        }
      }
    }
    if (
      (key === "items" || key === "additionalProperties") &&
      isSchemaRecord(value)
    ) {
      collectKeywords(value, keys);
    }
  }
  return keys;
};

describe("toAdvertisedJsonSchema", () => {
  it("drops nullable branches", () => {
    expect(
      toAdvertisedJsonSchema({ anyOf: [{ type: "string" }, { type: "null" }] })
    ).toEqual({
      type: "string",
    });
  });

  it("flattens a tagged union of objects into one object", () => {
    const advertised = toAdvertisedJsonSchema({
      anyOf: [
        {
          additionalProperties: true,
          properties: {
            kind: { enum: ["alpha"], type: "string" },
            x: { type: "number" },
          },
          required: ["kind", "x"],
          type: "object",
        },
        {
          additionalProperties: true,
          properties: {
            kind: { enum: ["beta"], type: "string" },
            y: { type: "string" },
          },
          required: ["kind", "y"],
          type: "object",
        },
      ],
    });

    expect(advertised.type).toBe("object");
    expect(advertised.required).toEqual(["kind"]);
    expect(advertised.properties).toEqual({
      kind: { enum: ["alpha", "beta"], type: "string" },
      x: { type: "number" },
      y: { type: "string" },
    });
  });

  it("drops non-finite number sentinel branches", () => {
    const advertised = toAdvertisedJsonSchema({
      anyOf: [
        { type: "number" },
        { enum: ["Infinity", "-Infinity", "NaN"], type: "string" },
      ],
    });
    expect(advertised).toEqual({ type: "number" });
  });

  it("strips enums that are not string valued", () => {
    expect(toAdvertisedJsonSchema({ enum: [1, 2], type: "number" })).toEqual({
      type: "number",
    });
    expect(toAdvertisedJsonSchema({ enum: ["a", 7] })).toEqual({
      enum: ["a"],
      type: "string",
    });
  });

  it("converts a string const to a single-value enum and drops other consts", () => {
    expect(toAdvertisedJsonSchema({ const: "alpha" })).toEqual({
      enum: ["alpha"],
      type: "string",
    });
    expect(toAdvertisedJsonSchema({ const: 7, type: "number" })).toEqual({
      type: "number",
    });
  });

  it("narrows type arrays that include null", () => {
    expect(toAdvertisedJsonSchema({ type: ["string", "null"] })).toEqual({
      type: "string",
    });
    expect(toAdvertisedJsonSchema({ type: ["null"] })).toEqual({});
  });

  it("keeps unions across different JSON types explicit", () => {
    const advertised = toAdvertisedJsonSchema({
      anyOf: [{ type: "string" }, { type: "boolean" }],
    });
    expect(advertised).toEqual({
      anyOf: [{ type: "string" }, { type: "boolean" }],
    });
  });

  it("rewrites nested properties and preserves descriptions", () => {
    const advertised = toAdvertisedJsonSchema({
      description: "Worker task",
      properties: {
        nested: {
          properties: { at: { anyOf: [{ type: "number" }, { type: "null" }] } },
          type: "object",
        },
        note: { anyOf: [{ type: "string" }, { type: "null" }] },
      },
      required: ["note"],
      type: "object",
    });

    expect(advertised.description).toBe("Worker task");
    expect(advertised.required).toEqual(["note"]);
    expect(advertised.properties).toEqual({
      nested: { properties: { at: { type: "number" } }, type: "object" },
      note: { type: "string" },
    });
  });

  it("compacts a real Effect parameter schema into a union-free declaration", () => {
    const document = Schema.toJsonSchemaDocument(
      Schema.Struct({
        edgeKind: Schema.Literals(["depends_on", "contract_data"]),
        note: Schema.optionalKey(Schema.NullOr(Schema.String)),
        retries: Schema.NullOr(Schema.Number),
      })
    );
    const advertised = toAdvertisedJsonSchema(document.schema);
    const keywords = collectKeywords(advertised);

    expect(keywords.has("anyOf")).toBe(false);
    expect(keywords.has("oneOf")).toBe(false);
    expect(advertised.properties).toEqual({
      edgeKind: { enum: ["depends_on", "contract_data"], type: "string" },
      note: { type: "string" },
      retries: { type: "number" },
    });
    expect(JSON.stringify(advertised)).not.toContain('"type":"null"');
  });
});
