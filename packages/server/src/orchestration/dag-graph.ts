/**
 * Pure, zero-DB task DAG validation and topological planning for Phase 2 inner
 * orchestration. Nothing here touches SQLite, Effect, or the harness layer so
 * the same rules can run in `transition_mission`, the scheduler, and tests.
 */

export type TaskRole = "contract" | "worker" | "wire" | "verify";

export type TaskEdgeKind = "depends_on" | "contract_data";

export interface TaskSpecInput {
  readonly key: string;
  readonly title: string;
  readonly description: string;
  readonly role?: TaskRole;
  readonly ownedPaths?: readonly string[];
  readonly outputSchemaJson?: string | null;
  readonly maxRetries?: number;
  readonly harnessId?: string | null;
  /** Ordered **Todo** steps the worker checklist starts from. */
  readonly todos?: readonly string[];
}

export interface TaskEdgeInput {
  readonly fromKey: string;
  readonly toKey: string;
  readonly kind?: TaskEdgeKind;
}

export interface DagValidationOptions {
  readonly maxDepth?: number;
  readonly maxFanOut?: number;
}

export interface NormalizedTaskSpec {
  readonly key: string;
  readonly title: string;
  readonly description: string;
  readonly role: TaskRole;
  readonly ownedPaths: readonly string[];
  readonly outputSchemaJson: string | null;
  readonly maxRetries: number;
  readonly harnessId: string | null;
  /** Ordered step checklist, empty when the spec authored none. */
  readonly todos: readonly string[];
}

export interface NormalizedTaskEdge {
  readonly fromKey: string;
  readonly toKey: string;
  readonly kind: TaskEdgeKind;
}

export interface ValidatedDag {
  readonly tasks: readonly NormalizedTaskSpec[];
  readonly edges: readonly NormalizedTaskEdge[];
  readonly waves: readonly (readonly string[])[];
  readonly readyKeys: readonly string[];
  readonly maxDepthObserved: number;
}

export interface OwnedPathOverlap {
  readonly aKey: string;
  readonly bKey: string;
  readonly overlap: string;
}

const DEFAULT_ROLE: TaskRole = "worker";
const DEFAULT_EDGE_KIND: TaskEdgeKind = "depends_on";
const DEFAULT_MAX_DEPTH = 8;
const DEFAULT_MAX_FAN_OUT = 16;
const DEFAULT_MAX_RETRIES = 2;
const TRAILING_SLASHES = /\/+$/;
const PATH_SEGMENT_SEPARATOR = "/";

/** Raised for every structural problem found while validating a task DAG. */
export class DagValidationError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "DagValidationError";
  }
}

const normalizeOwnedPaths = (paths: readonly string[] | undefined): readonly string[] => {
  if (!paths) {
    return [];
  }

  const normalized: string[] = [];
  for (const path of paths) {
    const trimmed = path.trim().replace(TRAILING_SLASHES, "");
    if (trimmed.length > 0) {
      normalized.push(trimmed);
    }
  }
  return normalized;
};

/** Trimmed, non-empty **Todo** steps in authored order. */
const normalizeTodos = (todos: readonly string[] | undefined): readonly string[] => {
  if (!todos) {
    return [];
  }

  const normalized: string[] = [];
  for (const todo of todos) {
    const trimmed = todo.trim();
    if (trimmed.length > 0) {
      normalized.push(trimmed);
    }
  }
  return normalized;
};

const normalizeTask = (task: TaskSpecInput): NormalizedTaskSpec => ({
  description: task.description,
  harnessId: task.harnessId ?? null,
  key: task.key.trim(),
  maxRetries: task.maxRetries ?? DEFAULT_MAX_RETRIES,
  outputSchemaJson: task.outputSchemaJson ?? null,
  ownedPaths: normalizeOwnedPaths(task.ownedPaths),
  role: task.role ?? DEFAULT_ROLE,
  title: task.title.trim(),
  todos: normalizeTodos(task.todos),
});

const isNestedPath = (prefix: string, path: string): boolean =>
  path.startsWith(`${prefix}${PATH_SEGMENT_SEPARATOR}`);

const describePathOverlap = (path: string, otherPath: string): string | null => {
  if (path === otherPath) {
    return path;
  }
  if (isNestedPath(path, otherPath)) {
    return path;
  }
  if (isNestedPath(otherPath, path)) {
    return otherPath;
  }
  return null;
};

/**
 * Depth-first walk of the unsettled part of the graph that returns the exact
 * cycle as a closed key path (`A -> B -> A`) instead of just "a cycle exists".
 */
const findCyclePath = (
  successors: ReadonlyMap<string, readonly string[]>,
  candidateKeys: readonly string[],
): readonly string[] | null => {
  const candidateSet = new Set(candidateKeys);
  const visited = new Set<string>();
  const stack: string[] = [];
  const stackIndex = new Map<string, number>();

  const visit = (key: string): readonly string[] | null => {
    const cycleStart = stackIndex.get(key);
    if (cycleStart !== undefined) {
      return [...stack.slice(cycleStart), key];
    }
    if (visited.has(key)) {
      return null;
    }

    visited.add(key);
    stackIndex.set(key, stack.length);
    stack.push(key);

    for (const successor of successors.get(key) ?? []) {
      if (!candidateSet.has(successor)) {
        continue;
      }
      const cycle = visit(successor);
      if (cycle) {
        stack.pop();
        stackIndex.delete(key);
        return cycle;
      }
    }

    stack.pop();
    stackIndex.delete(key);
    return null;
  };

  for (const key of candidateKeys) {
    const cycle = visit(key);
    if (cycle) {
      return cycle;
    }
  }
  return null;
};

/**
 * Validates a Mission task DAG and returns the normalized tasks, edges, the
 * deterministic level-by-level `waves` (input order preserved inside a wave),
 * the wave 0 `readyKeys`, and the observed depth.
 */
export const validateDagGraph = (
  tasks: readonly TaskSpecInput[],
  edges: readonly TaskEdgeInput[],
  options: DagValidationOptions = {},
): ValidatedDag => {
  if (tasks.length === 0) {
    throw new DagValidationError("DAG must contain at least one task");
  }

  const maxDepth = options.maxDepth ?? DEFAULT_MAX_DEPTH;
  const maxFanOut = options.maxFanOut ?? DEFAULT_MAX_FAN_OUT;

  const normalizedTasks: NormalizedTaskSpec[] = [];
  const taskIndexByKey = new Map<string, number>();

  for (const [index, task] of tasks.entries()) {
    const key = task.key.trim();
    if (key.length === 0) {
      throw new DagValidationError(`Task at index ${index} must have a non-empty key`);
    }
    if (task.title.trim().length === 0) {
      throw new DagValidationError(`Task "${key}" must have a non-empty title`);
    }
    if (taskIndexByKey.has(key)) {
      throw new DagValidationError(`Duplicate task key: ${key}`);
    }

    taskIndexByKey.set(key, index);
    normalizedTasks.push(normalizeTask(task));
  }

  const normalizedEdges: NormalizedTaskEdge[] = [];
  const seenEdges = new Set<string>();
  const successors = new Map<string, string[]>();
  const inDegree = new Map<string, number>();

  for (const key of taskIndexByKey.keys()) {
    successors.set(key, []);
    inDegree.set(key, 0);
  }

  for (const edge of edges) {
    const fromKey = edge.fromKey.trim();
    const toKey = edge.toKey.trim();

    if (!taskIndexByKey.has(fromKey)) {
      throw new DagValidationError(`Unknown edge source key: ${fromKey}`);
    }
    if (!taskIndexByKey.has(toKey)) {
      throw new DagValidationError(`Unknown edge target key: ${toKey}`);
    }
    if (fromKey === toKey) {
      throw new DagValidationError(`Self-loop detected on task: ${fromKey}`);
    }

    const edgeIdentity = `${fromKey}\u0000${toKey}`;
    if (seenEdges.has(edgeIdentity)) {
      throw new DagValidationError(`Duplicate edge: ${fromKey} -> ${toKey}`);
    }
    seenEdges.add(edgeIdentity);

    normalizedEdges.push({ fromKey, kind: edge.kind ?? DEFAULT_EDGE_KIND, toKey });

    const outgoing = successors.get(fromKey);
    if (outgoing) {
      outgoing.push(toKey);
    }
    inDegree.set(toKey, (inDegree.get(toKey) ?? 0) + 1);
  }

  const compareByInputOrder = (left: string, right: string): number =>
    (taskIndexByKey.get(left) ?? 0) - (taskIndexByKey.get(right) ?? 0);

  const remainingInDegree = new Map(inDegree);
  const waves: (readonly string[])[] = [];
  let frontier: string[] = [];

  for (const key of taskIndexByKey.keys()) {
    if ((remainingInDegree.get(key) ?? 0) === 0) {
      frontier.push(key);
    }
  }

  while (frontier.length > 0) {
    waves.push(frontier);

    const next: string[] = [];
    for (const key of frontier) {
      for (const successor of successors.get(key) ?? []) {
        const degree = (remainingInDegree.get(successor) ?? 0) - 1;
        remainingInDegree.set(successor, degree);
        if (degree === 0) {
          next.push(successor);
        }
      }
    }
    next.sort(compareByInputOrder);
    frontier = next;
  }

  let settledCount = 0;
  for (const wave of waves) {
    settledCount += wave.length;
  }

  if (settledCount < normalizedTasks.length) {
    const unsettledKeys = [...taskIndexByKey.keys()].filter(
      (key) => (remainingInDegree.get(key) ?? 0) > 0,
    );
    const cyclePath = findCyclePath(successors, unsettledKeys);
    const renderedCycle = cyclePath ? cyclePath.join(" -> ") : unsettledKeys.join(", ");
    throw new DagValidationError(`Cycle detected: ${renderedCycle}`);
  }

  const maxDepthObserved = waves.length;
  if (maxDepthObserved > maxDepth) {
    throw new DagValidationError(`DAG depth ${maxDepthObserved} exceeds maxDepth ${maxDepth}`);
  }

  let widestWave = 0;
  for (const wave of waves) {
    widestWave = Math.max(widestWave, wave.length);
  }

  let highestOutDegree = 0;
  for (const key of taskIndexByKey.keys()) {
    highestOutDegree = Math.max(highestOutDegree, (successors.get(key) ?? []).length);
  }

  const fanOutObserved = Math.max(widestWave, highestOutDegree);
  if (fanOutObserved > maxFanOut) {
    throw new DagValidationError(`DAG fan-out ${fanOutObserved} exceeds maxFanOut ${maxFanOut}`);
  }

  return {
    edges: normalizedEdges,
    maxDepthObserved,
    readyKeys: waves[0] ?? [],
    tasks: normalizedTasks,
    waves,
  };
};

/**
 * Flags tasks whose `ownedPaths` overlap by path prefix so `max` contract-first
 * mode can reject two siblings claiming `packages/server/src` and
 * `packages/server/src/db`. Callers decide which tasks count as siblings; this
 * helper compares every pair below the diagonal and reports the deepest shared
 * prefix once per overlapping pair.
 */
export const detectOverlappingOwnedPaths = (
  tasks: readonly TaskSpecInput[],
): readonly OwnedPathOverlap[] => {
  const entries = tasks.map((task) => ({
    key: task.key.trim(),
    paths: normalizeOwnedPaths(task.ownedPaths),
  }));

  const overlaps: OwnedPathOverlap[] = [];

  for (const [index, entry] of entries.entries()) {
    if (entry.paths.length === 0) {
      continue;
    }

    for (const otherEntry of entries.slice(index + 1)) {
      let deepestOverlap: string | null = null;

      for (const path of entry.paths) {
        for (const otherPath of otherEntry.paths) {
          const overlap = describePathOverlap(path, otherPath);
          if (overlap === null) {
            continue;
          }
          if (deepestOverlap === null || overlap.length > deepestOverlap.length) {
            deepestOverlap = overlap;
          }
        }
      }

      if (deepestOverlap !== null) {
        overlaps.push({ aKey: entry.key, bKey: otherEntry.key, overlap: deepestOverlap });
      }
    }
  }

  return overlaps;
};
