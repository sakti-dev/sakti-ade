import { describe, expect, it } from "vite-plus/test";

import { DagValidationError, detectOverlappingOwnedPaths, validateDagGraph } from "../dag-graph.ts";
import type { TaskEdgeInput, TaskSpecInput } from "../dag-graph.ts";

const task = (key: string, overrides: Partial<TaskSpecInput> = {}): TaskSpecInput => ({
  description: `Do ${key}`,
  key,
  title: `Task ${key}`,
  ...overrides,
});

const edge = (fromKey: string, toKey: string, kind?: TaskEdgeInput["kind"]): TaskEdgeInput =>
  kind === undefined ? { fromKey, toKey } : { fromKey, kind, toKey };

describe("validateDagGraph topologies", () => {
  it("plans a linear chain as one task per wave", () => {
    const dag = validateDagGraph(
      [task("A"), task("B"), task("C")],
      [edge("A", "B"), edge("B", "C")],
    );

    expect(dag.waves).toStrictEqual([["A"], ["B"], ["C"]]);
    expect(dag.readyKeys).toStrictEqual(["A"]);
    expect(dag.maxDepthObserved).toBe(3);
  });

  it("plans a diamond as three waves with a single root", () => {
    const dag = validateDagGraph(
      [task("A"), task("B"), task("C"), task("D")],
      [edge("A", "B"), edge("A", "C"), edge("B", "D"), edge("C", "D")],
    );

    expect(dag.waves).toStrictEqual([["A"], ["B", "C"], ["D"]]);
    expect(dag.readyKeys).toStrictEqual(["A"]);
    expect(dag.maxDepthObserved).toBe(3);
  });

  it("treats independent tasks as a single wave of ready roots", () => {
    const dag = validateDagGraph([task("A"), task("B"), task("C")], []);

    expect(dag.waves).toStrictEqual([["A", "B", "C"]]);
    expect(dag.readyKeys).toStrictEqual(["A", "B", "C"]);
    expect(dag.maxDepthObserved).toBe(1);
  });

  it("keeps input order inside a wave regardless of edge order", () => {
    const dag = validateDagGraph(
      [task("root"), task("zeta"), task("alpha"), task("mid")],
      [edge("root", "alpha"), edge("root", "zeta"), edge("alpha", "mid"), edge("zeta", "mid")],
    );

    expect(dag.waves).toStrictEqual([["root"], ["zeta", "alpha"], ["mid"]]);
  });

  it("normalizes optional task and edge fields", () => {
    const dag = validateDagGraph(
      [
        {
          description: "contract",
          key: "  spec  ",
          outputSchemaJson: '{"type":"object"}',
          ownedPaths: ["packages/server/src/", "  ", "packages/server/src/db"],
          role: "contract",
          title: "  Spec  ",
          todos: ["  read the schema  ", "", "   ", "write the migration"],
        },
        task("build"),
      ],
      [edge("spec", "build", "contract_data")],
    );

    expect(dag.tasks[0]).toStrictEqual({
      description: "contract",
      harnessId: null,
      key: "spec",
      maxRetries: 2,
      outputSchemaJson: '{"type":"object"}',
      ownedPaths: ["packages/server/src", "packages/server/src/db"],
      role: "contract",
      title: "Spec",
      todos: ["read the schema", "write the migration"],
    });
    expect(dag.tasks[1]).toStrictEqual({
      description: "Do build",
      harnessId: null,
      key: "build",
      maxRetries: 2,
      outputSchemaJson: null,
      ownedPaths: [],
      role: "worker",
      title: "Task build",
      todos: [],
    });
    expect(dag.edges).toStrictEqual([{ fromKey: "spec", kind: "contract_data", toKey: "build" }]);
  });

  it("defaults edge kind to depends_on and keeps explicit retries", () => {
    const dag = validateDagGraph([task("A", { maxRetries: 0 }), task("B")], [edge("A", "B")]);

    expect(dag.edges[0]?.kind).toBe("depends_on");
    expect(dag.tasks[0]?.maxRetries).toBe(0);
  });
});

describe("validateDagGraph rejections", () => {
  it("rejects an empty task list", () => {
    expect(() => validateDagGraph([], [])).toThrow(DagValidationError);
    expect(() => validateDagGraph([], [])).toThrow("DAG must contain at least one task");
  });

  it("rejects blank keys and titles", () => {
    expect(() => validateDagGraph([task("   ")], [])).toThrow("non-empty key");
    expect(() => validateDagGraph([task("A", { title: "  " })], [])).toThrow(
      'Task "A" must have a non-empty title',
    );
  });

  it("rejects duplicate task keys", () => {
    expect(() => validateDagGraph([task("A"), task("A")], [])).toThrow(DagValidationError);
    expect(() => validateDagGraph([task("A"), task("A")], [])).toThrow("Duplicate task key: A");
    expect(() => validateDagGraph([task("A"), task(" A ")], [])).toThrow("Duplicate task key: A");
  });

  it("rejects unknown edge endpoints", () => {
    expect(() => validateDagGraph([task("A")], [edge("A", "ghost")])).toThrow(
      "Unknown edge target key: ghost",
    );
    expect(() => validateDagGraph([task("A")], [edge("ghost", "A")])).toThrow(
      "Unknown edge source key: ghost",
    );
  });

  it("rejects self-loops", () => {
    expect(() => validateDagGraph([task("A")], [edge("A", "A")])).toThrow(
      "Self-loop detected on task: A",
    );
  });

  it("rejects duplicate edges", () => {
    expect(() =>
      validateDagGraph([task("A"), task("B")], [edge("A", "B"), edge("A", "B", "contract_data")]),
    ).toThrow("Duplicate edge: A -> B");
  });

  it("reports the exact two-node cycle path", () => {
    expect(() =>
      validateDagGraph([task("A"), task("B")], [edge("A", "B"), edge("B", "A")]),
    ).toThrow("Cycle detected: A -> B -> A");
  });

  it("reports the exact three-node cycle path", () => {
    expect(() =>
      validateDagGraph(
        [task("A"), task("B"), task("C")],
        [edge("A", "B"), edge("B", "C"), edge("C", "A")],
      ),
    ).toThrow("Cycle detected: A -> B -> C -> A");
  });

  it("reports a cycle reachable only from a downstream task", () => {
    expect(() =>
      validateDagGraph(
        [task("A"), task("B"), task("C"), task("D")],
        [edge("A", "B"), edge("B", "C"), edge("C", "B"), edge("B", "D")],
      ),
    ).toThrow("Cycle detected: B -> C -> B");
  });
});

describe("validateDagGraph bounds", () => {
  const chain = (length: number): readonly TaskSpecInput[] =>
    Array.from({ length }, (_unused, index) => task(`T${index}`));

  const chainEdges = (length: number): readonly TaskEdgeInput[] =>
    Array.from({ length: length - 1 }, (_unused, index) => edge(`T${index}`, `T${index + 1}`));

  it("allows the default depth of 8 and rejects 9", () => {
    expect(validateDagGraph(chain(8), chainEdges(8)).maxDepthObserved).toBe(8);
    expect(() => validateDagGraph(chain(9), chainEdges(9))).toThrow(
      "DAG depth 9 exceeds maxDepth 8",
    );
  });

  it("honors a custom maxDepth", () => {
    expect(() => validateDagGraph(chain(3), chainEdges(3), { maxDepth: 2 })).toThrow(
      "DAG depth 3 exceeds maxDepth 2",
    );
    expect(validateDagGraph(chain(3), chainEdges(3), { maxDepth: 3 }).maxDepthObserved).toBe(3);
  });

  it("rejects out-degree above maxFanOut", () => {
    expect(() =>
      validateDagGraph(
        [task("A"), task("B"), task("C"), task("D")],
        [edge("A", "B"), edge("A", "C"), edge("A", "D")],
        {
          maxFanOut: 2,
        },
      ),
    ).toThrow("DAG fan-out 3 exceeds maxFanOut 2");
  });

  it("rejects wave width above maxFanOut", () => {
    expect(() => validateDagGraph([task("A"), task("B"), task("C")], [], { maxFanOut: 2 })).toThrow(
      "DAG fan-out 3 exceeds maxFanOut 2",
    );
  });

  it("allows the default fan-out of 16 and rejects 17", () => {
    const wide = Array.from({ length: 16 }, (_unused, index) => task(`T${index}`));
    expect(validateDagGraph(wide, []).readyKeys).toHaveLength(16);

    const tooWide = Array.from({ length: 17 }, (_unused, index) => task(`T${index}`));
    expect(() => validateDagGraph(tooWide, [])).toThrow("DAG fan-out 17 exceeds maxFanOut 16");
  });
});

describe("detectOverlappingOwnedPaths", () => {
  it("flags a prefix overlap between sibling owned paths", () => {
    const overlaps = detectOverlappingOwnedPaths([
      task("store", { ownedPaths: ["packages/server/src/db"] }),
      task("graph", { ownedPaths: ["packages/server/src"] }),
    ]);

    expect(overlaps).toStrictEqual([
      { aKey: "store", bKey: "graph", overlap: "packages/server/src" },
    ]);
  });

  it("ignores disjoint paths", () => {
    const overlaps = detectOverlappingOwnedPaths([
      task("server", { ownedPaths: ["packages/server"] }),
      task("desktop", { ownedPaths: ["apps/desktop"] }),
    ]);

    expect(overlaps).toStrictEqual([]);
  });

  it("flags identical paths and normalizes trailing slashes", () => {
    const overlaps = detectOverlappingOwnedPaths([
      task("a", { ownedPaths: ["packages/server/src/"] }),
      task("b", { ownedPaths: ["packages/server/src"] }),
    ]);

    expect(overlaps).toStrictEqual([{ aKey: "a", bKey: "b", overlap: "packages/server/src" }]);
  });

  it("reports each overlapping pair once and skips tasks without owned paths", () => {
    const overlaps = detectOverlappingOwnedPaths([
      task("contract", { ownedPaths: ["packages/server/src/orchestration"] }),
      task("worker", { ownedPaths: ["packages/server/src/orchestration"] }),
      task("verify"),
      task("wire", { ownedPaths: ["packages/server/src", "packages/server/src/orchestration"] }),
    ]);

    expect(overlaps).toStrictEqual([
      { aKey: "contract", bKey: "worker", overlap: "packages/server/src/orchestration" },
      { aKey: "contract", bKey: "wire", overlap: "packages/server/src/orchestration" },
      { aKey: "worker", bKey: "wire", overlap: "packages/server/src/orchestration" },
    ]);
  });

  it("does not treat a shared segment-less prefix as nested", () => {
    const overlaps = detectOverlappingOwnedPaths([
      task("a", { ownedPaths: ["packages/server"] }),
      task("b", { ownedPaths: ["packages/server-extra"] }),
    ]);

    expect(overlaps).toStrictEqual([]);
  });
});
