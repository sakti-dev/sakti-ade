import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import { Effect, Exit, Scope } from "effect";
import { describe, expect, it } from "vite-plus/test";

import type {
  ProjectWithWorkspacesDto,
  ServerEvent,
  TurnSummaryDto,
  WorkspaceRowDto,
} from "../protocol.ts";
import { startRuntime, type RuntimeHandle } from "../runtime.ts";

const HARNESS_SCRIPT_PATH = path.resolve(
  import.meta.dirname,
  "../harness/mock-acp-harness.ts"
);

const AUTH = { authorization: "Bearer test-token" };

const git = (cwd: string, args: readonly string[]): string =>
  execFileSync("git", [...args], { cwd, encoding: "utf8" });

const makeTempDir = (prefix: string): string =>
  fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), prefix)));

/**
 * A temp project repo: one commit, `node_modules` gitignored and present, so
 * worktree creation has a HEAD and a dependency cache to symlink.
 */
const makeProjectRepo = (dir: string): string => {
  const root = path.join(dir, "repo");
  fs.mkdirSync(root);
  git(root, ["init", "-q", "-b", "main"]);
  git(root, ["config", "user.email", "test@example.com"]);
  git(root, ["config", "user.name", "Test"]);
  fs.writeFileSync(path.join(root, ".gitignore"), "node_modules\n");
  fs.writeFileSync(path.join(root, "README.md"), "root\n");
  fs.mkdirSync(path.join(root, "node_modules", "left-pad"), {
    recursive: true,
  });
  fs.writeFileSync(
    path.join(root, "node_modules", "left-pad", "index.js"),
    "module.exports = 1;\n"
  );
  git(root, ["add", "."]);
  git(root, ["commit", "-q", "-m", "init"]);
  return root;
};

interface TestRuntime {
  readonly httpUrl: string;
  readonly historyStore: RuntimeHandle["historyStore"];
  readonly worktreesRoot: string;
  readonly stop: () => Promise<void>;
}

/** Harness currently assigned to a workspace row (`workspaces.harness_id`). */
const workspaceHarness = async (
  runtime: TestRuntime,
  workspaceId: string
): Promise<string | null> =>
  (
    await Effect.runPromise(
      runtime.historyStore.getWorkspaceSession(workspaceId)
    )
  )?.harnessId ?? null;

const startTestRuntime = async (dir: string): Promise<TestRuntime> => {
  const scope = Effect.runSync(Scope.make());
  const runtime = await Effect.runPromise(
    startRuntime({
      dbPath: path.join(dir, "history.sqlite3"),
      harnessScriptPath: HARNESS_SCRIPT_PATH,
      token: "test-token",
    }).pipe(Scope.provide(scope))
  );
  return {
    historyStore: runtime.historyStore,
    httpUrl: runtime.httpUrl,
    stop: () => Effect.runPromise(Scope.close(scope, Exit.void)),
    worktreesRoot: runtime.worktreesRoot,
  };
};

interface EventCollector {
  readonly events: ServerEvent[];
  readonly next: (
    predicate: (event: ServerEvent) => boolean,
    label: string,
    timeoutMs?: number
  ) => Promise<ServerEvent>;
}

const openWs = async (url: string): Promise<WebSocket> => {
  const ws = new WebSocket(url);
  await new Promise<void>((resolve, reject) => {
    ws.addEventListener("open", () => resolve(), { once: true });
    ws.addEventListener("error", () => reject(new Error("ws open failed")), {
      once: true,
    });
  });
  return ws;
};

const collectEvents = (ws: WebSocket): EventCollector => {
  const events: ServerEvent[] = [];
  const waiters = new Set<{
    predicate: (event: ServerEvent) => boolean;
    resolve: (event: ServerEvent) => void;
    reject: (error: Error) => void;
    timer: NodeJS.Timeout;
    label: string;
  }>();

  ws.addEventListener("message", (message) => {
    const event = JSON.parse(String(message.data)) as ServerEvent;
    events.push(event);
    for (const waiter of [...waiters]) {
      if (waiter.predicate(event)) {
        clearTimeout(waiter.timer);
        waiters.delete(waiter);
        waiter.resolve(event);
      }
    }
  });

  const next = (
    predicate: (event: ServerEvent) => boolean,
    label: string,
    timeoutMs = 10_000
  ): Promise<ServerEvent> =>
    new Promise((resolve, reject) => {
      const waiter = {
        label,
        predicate,
        reject,
        resolve,
        timer: setTimeout(() => {
          waiters.delete(waiter);
          reject(new Error(`timed out waiting for ${label}`));
        }, timeoutMs),
      };
      waiters.add(waiter);
    });

  return { events, next };
};

interface McpFrame {
  readonly id?: number | null;
  readonly result?: {
    readonly tools?: readonly { name: string }[];
    readonly content?: readonly { text: string; type: string }[];
    readonly isError?: boolean;
    readonly serverInfo?: { name: string };
  };
  readonly error?: { code: number; message: string };
}

const mcpPost = async (
  httpUrl: string,
  workspaceId: string,
  body: unknown,
  token = "test-token"
): Promise<{ status: number; frame: McpFrame | null }> => {
  const response = await fetch(`${httpUrl}/mcp`, {
    body: JSON.stringify(body),
    headers: {
      "content-type": "application/json",
      "x-sakti-token": token,
      "x-sakti-workspace-id": workspaceId,
    },
    method: "POST",
  });
  const text = await response.text();
  return {
    frame: text.length === 0 ? null : (JSON.parse(text) as McpFrame),
    status: response.status,
  };
};

const mcpTools = async (
  httpUrl: string,
  workspaceId: string
): Promise<readonly string[]> => {
  const { frame } = await mcpPost(httpUrl, workspaceId, {
    id: 2,
    jsonrpc: "2.0",
    method: "tools/list",
  });
  return (frame?.result?.tools ?? []).map((tool) => tool.name);
};

const mcpCall = async (
  httpUrl: string,
  workspaceId: string,
  name: string,
  args: Record<string, unknown>
): Promise<{
  isError: boolean;
  text: string;
}> => {
  const { frame } = await mcpPost(httpUrl, workspaceId, {
    id: 3,
    jsonrpc: "2.0",
    method: "tools/call",
    params: { arguments: args, name },
  });
  const content = frame?.result?.content ?? [];
  return {
    isError: frame?.result?.isError === true,
    text: content.map((part) => part.text).join("\n"),
  };
};

const registerProject = async (
  httpUrl: string,
  rootPath: string
): Promise<ProjectWithWorkspacesDto> => {
  const response = await fetch(`${httpUrl}/projects`, {
    body: JSON.stringify({ rootPath }),
    headers: { "content-type": "application/json", ...AUTH },
    method: "POST",
  });
  const body = (await response.json()) as {
    project: ProjectWithWorkspacesDto;
  };
  return body.project;
};

const readProject = async (
  httpUrl: string,
  projectId: string
): Promise<ProjectWithWorkspacesDto> => {
  const response = await fetch(`${httpUrl}/projects`, { headers: AUTH });
  const body = (await response.json()) as {
    projects: ProjectWithWorkspacesDto[];
  };
  const project = body.projects.find((candidate) => candidate.id === projectId);
  if (project === undefined) {
    throw new Error(`project ${projectId} not found`);
  }
  return project;
};

const readMission = async (
  httpUrl: string,
  workspaceId: string
): Promise<WorkspaceRowDto> => {
  const response = await fetch(
    `${httpUrl}/workspaces/${encodeURIComponent(workspaceId)}/mission`,
    { headers: AUTH }
  );
  const body = (await response.json()) as { mission: WorkspaceRowDto };
  return body.mission;
};

/** Polls the Mission row until `predicate` holds (server-side transitions are async). */
const waitForMission = async (
  httpUrl: string,
  workspaceId: string,
  predicate: (mission: WorkspaceRowDto) => boolean,
  label: string,
  timeoutMs = 10_000
): Promise<WorkspaceRowDto> => {
  const deadline = Date.now() + timeoutMs;
  let last = await readMission(httpUrl, workspaceId);
  while (Date.now() < deadline) {
    if (predicate(last)) {
      return last;
    }
    await new Promise((resolve) => setTimeout(resolve, 25));
    last = await readMission(httpUrl, workspaceId);
  }
  throw new Error(
    `timed out waiting for ${label}; mission is ${JSON.stringify({
      phase: last.phase,
      reviewRound: last.reviewRound,
      status: last.status,
    })}`
  );
};

/** Polls until the newest turn of the workspace is settled. */
const waitForLatestTurnSettled = async (
  httpUrl: string,
  workspaceId: string,
  label: string,
  timeoutMs = 10_000
): Promise<TurnSummaryDto> => {
  const deadline = Date.now() + timeoutMs;
  let turns = await readTurns(httpUrl, workspaceId);
  while (Date.now() < deadline) {
    const latest = turns.at(-1);
    if (latest !== undefined && latest.status !== "streaming") {
      return latest;
    }
    await new Promise((resolve) => setTimeout(resolve, 25));
    turns = await readTurns(httpUrl, workspaceId);
  }
  throw new Error(`timed out waiting for ${label}`);
};

const postMissionAction = async (
  httpUrl: string,
  workspaceId: string,
  route: string
): Promise<{ status: number; body: unknown }> => {
  const response = await fetch(
    `${httpUrl}/workspaces/${encodeURIComponent(workspaceId)}/${route}`,
    { headers: AUTH, method: "POST" }
  );
  const text = await response.text();
  return {
    body: text.length === 0 ? null : (JSON.parse(text) as unknown),
    status: response.status,
  };
};

const readTurns = async (
  httpUrl: string,
  workspaceId: string
): Promise<readonly TurnSummaryDto[]> => {
  const response = await fetch(
    `${httpUrl}/workspaces/${encodeURIComponent(workspaceId)}/turns`,
    { headers: AUTH }
  );
  const body = (await response.json()) as { turns: TurnSummaryDto[] };
  return body.turns;
};

/** Text of every block of one workspace's turns, oldest first. */
const turnText = (turns: readonly TurnSummaryDto[]): string =>
  turns
    .flatMap((turn) =>
      turn.blocks.map((block) =>
        block.payload.kind === "text" ? block.payload.text : ""
      )
    )
    .join("\n");

const findMission = (
  project: ProjectWithWorkspacesDto,
  name: string
): WorkspaceRowDto => {
  const mission = project.workspaces.find(
    (workspace) => workspace.kind === "mission" && workspace.name === name
  );
  if (mission === undefined) {
    throw new Error(`mission ${name} not found`);
  }
  return mission;
};

const waitForTurnEnd = (
  collector: EventCollector,
  workspaceId: string
): Promise<ServerEvent> =>
  collector.next(
    (event) => event.type === "turn.end" && event.workspaceId === workspaceId,
    `turn.end for ${workspaceId}`
  );

describe("/mcp role scoping", () => {
  it("authenticates by header, scopes tools per workspace kind, and rejects server/discover", async () => {
    const dir = makeTempDir("sakti-mcp-scope-");
    const runtime = await startTestRuntime(dir);
    const ws = await openWs(
      `${runtime.httpUrl.replace("http", "ws")}/ws?token=test-token`
    );
    try {
      const root = makeProjectRepo(dir);
      const project = await registerProject(runtime.httpUrl, root);
      const planId = `${project.id}:plan`;

      const unauthorized = await mcpPost(
        runtime.httpUrl,
        planId,
        { jsonrpc: "2.0", method: "tools/list" },
        "wrong-token"
      );
      expect(unauthorized.status).toBe(401);

      const missingScope = await fetch(`${runtime.httpUrl}/mcp`, {
        body: JSON.stringify({ jsonrpc: "2.0", method: "tools/list" }),
        headers: {
          "content-type": "application/json",
          "x-sakti-token": "test-token",
        },
        method: "POST",
      });
      expect(missingScope.status).toBe(400);

      // Harnesses probe before `initialize`; that must not break the session.
      const discover = await mcpPost(runtime.httpUrl, planId, {
        id: 1,
        jsonrpc: "2.0",
        method: "server/discover",
      });
      expect(discover.status).toBe(200);
      expect(discover.frame?.error).toStrictEqual({
        code: -32601,
        message: "Method not found: server/discover",
      });

      const initialize = await mcpPost(runtime.httpUrl, planId, {
        id: 1,
        jsonrpc: "2.0",
        method: "initialize",
        params: { protocolVersion: 1 },
      });
      expect(initialize.frame?.result?.serverInfo?.name).toBe("sakti");

      const initialized = await mcpPost(runtime.httpUrl, planId, {
        jsonrpc: "2.0",
        method: "notifications/initialized",
      });
      expect(initialized.status).toBe(202);

      expect(await mcpTools(runtime.httpUrl, planId)).toStrictEqual([
        "create_mission",
        "list_missions",
        "get_mission",
      ]);

      // A Mission session gets only its own lifecycle tool. The specify turn
      // starts in parallel, so watch for its end before delegating.
      const collector = collectEvents(ws);
      const specifyEnd = collector.next(
        (event) =>
          event.type === "turn.end" && event.workspaceId === "repo:scope-probe",
        "specify turn.end"
      );
      const mission = await mcpCall(runtime.httpUrl, planId, "create_mission", {
        goal: "Scope probe mission",
        name: "Scope probe",
      });
      expect(mission.isError).toBe(false);
      const missionRow = findMission(
        await readProject(runtime.httpUrl, project.id),
        "Scope probe"
      );
      expect(await mcpTools(runtime.httpUrl, missionRow.id)).toStrictEqual([
        "transition_mission",
      ]);

      // Plan cannot transition a Mission, and a Mission cannot delegate.
      const planTransition = await mcpCall(
        runtime.httpUrl,
        planId,
        "transition_mission",
        { to: "build" }
      );
      expect(planTransition.isError).toBe(true);
      expect(planTransition.text).toContain(
        "not available to a plan workspace"
      );
      const missionDelegate = await mcpCall(
        runtime.httpUrl,
        missionRow.id,
        "create_mission",
        { goal: "nope", name: "nope" }
      );
      expect(missionDelegate.isError).toBe(true);
      expect(missionDelegate.text).toContain(
        "not available to a mission workspace"
      );

      await specifyEnd;
      const specifyText = turnText(
        await readTurns(runtime.httpUrl, missionRow.id)
      );
      expect(specifyText).toContain(
        "You are the Specify agent for this Mission"
      );
      expect(specifyText).toContain("Scope probe mission");
    } finally {
      ws.close();
      await runtime.stop();
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});

describe("Mission worktrees", () => {
  it("allocates a git worktree on sakti/<slug>, symlinks dependency dirs, and rejects non-git projects", async () => {
    const dir = makeTempDir("sakti-mission-worktree-");
    const runtime = await startTestRuntime(dir);
    try {
      const root = makeProjectRepo(dir);
      const project = await registerProject(runtime.httpUrl, root);
      const planId = `${project.id}:plan`;

      const created = await mcpCall(runtime.httpUrl, planId, "create_mission", {
        goal: "Add the worktree plumbing",
        name: "Worktree Plumbing",
      });
      expect(created.isError).toBe(false);

      const project2 = await readProject(runtime.httpUrl, project.id);
      const mission = findMission(project2, "Worktree Plumbing");
      expect(mission.status).toBe("todo");
      expect(mission.phase).toBe("specify");
      expect(mission.goal).toBe("Add the worktree plumbing");
      expect(mission.branch).toBe("sakti/worktree-plumbing");
      expect(mission.baseBranch).toBe("main");
      expect(mission.reviewRound).toBe(0);
      expect(mission.pendingApproval).toBeNull();
      expect(mission.worktreePath).toBe(
        path.join(runtime.worktreesRoot, project.id, "worktree-plumbing")
      );
      expect(fs.existsSync(mission.worktreePath ?? "")).toBe(true);
      expect(
        fs.realpathSync(mission.worktreePath ?? "") === fs.realpathSync(root)
      ).toBe(false);

      // Branch lives on the Mission branch, HEAD committed by `worktree add`.
      expect(
        git(root, ["branch", "--list", "sakti/worktree-plumbing"])
      ).toContain("sakti/worktree-plumbing");
      expect(
        git(mission.worktreePath ?? root, [
          "rev-parse",
          "--abbrev-ref",
          "HEAD",
        ]).trim()
      ).toBe("sakti/worktree-plumbing");

      // Present, gitignored dependency caches are symlinked, not copied.
      const linked = path.join(mission.worktreePath ?? "", "node_modules");
      expect(fs.lstatSync(linked).isSymbolicLink()).toBe(true);
      expect(fs.realpathSync(linked)).toBe(
        fs.realpathSync(path.join(root, "node_modules"))
      );

      // Slug collisions auto-suffix instead of failing.
      const second = await mcpCall(runtime.httpUrl, planId, "create_mission", {
        goal: "Second pass at the same task",
        name: "Worktree Plumbing",
      });
      expect(second.isError).toBe(false);
      const project3 = await readProject(runtime.httpUrl, project.id);
      const branches = project3.workspaces
        .filter((workspace) => workspace.kind === "mission")
        .map((workspace) => workspace.branch);
      expect(branches).toStrictEqual([
        "sakti/worktree-plumbing",
        "sakti/worktree-plumbing-2",
      ]);

      const listed = await mcpCall(
        runtime.httpUrl,
        planId,
        "list_missions",
        {}
      );
      expect(listed.text).toContain("sakti/worktree-plumbing-2");
      const got = await mcpCall(runtime.httpUrl, planId, "get_mission", {
        missionId: mission.id,
      });
      expect(got.text).toContain("Worktree Plumbing");

      // `create_mission({ harnessId })` assigns the Mission's harness while
      // the workspace row keeps the default when it is omitted.
      const agyMissionResult = await mcpCall(
        runtime.httpUrl,
        planId,
        "create_mission",
        {
          goal: "Run the mission on Antigravity",
          harnessId: "antigravity",
          name: "Antigravity Mission",
        }
      );
      expect(agyMissionResult.isError).toBe(false);
      const agyMission = findMission(
        await readProject(runtime.httpUrl, project.id),
        "Antigravity Mission"
      );
      expect(await workspaceHarness(runtime, agyMission.id)).toBe(
        "antigravity"
      );
      expect(await workspaceHarness(runtime, mission.id)).toBe("vibe-acp");
      await waitForLatestTurnSettled(
        runtime.httpUrl,
        agyMission.id,
        "agy specify"
      );

      // A repo without commits cannot be delegated to.
      const emptyRepo = path.join(dir, "empty-repo");
      fs.mkdirSync(emptyRepo);
      git(emptyRepo, ["init", "-q", "-b", "main"]);
      const emptyProject = await registerProject(runtime.httpUrl, emptyRepo);
      const rejected = await mcpCall(
        runtime.httpUrl,
        `${emptyProject.id}:plan`,
        "create_mission",
        { goal: "no head", name: "No Head" }
      );
      expect(rejected.isError).toBe(true);
      expect(rejected.text).toContain("no commits yet");
    } finally {
      await runtime.stop();
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});

describe("Mission lifecycle", () => {
  it("gates Approve to Build, reviews in a fresh session, merges, and archives", async () => {
    const dir = makeTempDir("sakti-mission-lifecycle-");
    const runtime = await startTestRuntime(dir);
    const ws = await openWs(
      `${runtime.httpUrl.replace("http", "ws")}/ws?token=test-token`
    );
    const collector = collectEvents(ws);
    try {
      const root = makeProjectRepo(dir);
      const project = await registerProject(runtime.httpUrl, root);
      const planId = `${project.id}:plan`;

      const createdWaiter = collector.next(
        (event) =>
          event.type === "projects.changed" &&
          event.reason === "mission_created",
        "projects.changed mission_created"
      );
      const specifyWaiter = collector.next(
        (event) =>
          event.type === "turn.end" &&
          event.workspaceId === "repo:timeline-divider",
        "specify turn.end"
      );
      await mcpCall(runtime.httpUrl, planId, "create_mission", {
        goal: "Ship the timeline divider",
        name: "Timeline Divider",
      });
      const changed = await createdWaiter;
      expect(
        changed.type === "projects.changed" ? changed.projectId : null
      ).toBe(project.id);
      await specifyWaiter;

      const missionId = findMission(
        await readProject(runtime.httpUrl, project.id),
        "Timeline Divider"
      ).id;
      collector.events.length = 0;

      // `session/new` advertises the built-in `/mcp` server for this workspace.
      const probeEnd = waitForTurnEnd(collector, missionId);
      ws.send(
        JSON.stringify({
          text: "mcp_probe",
          type: "chat.send",
          workspaceId: missionId,
        })
      );
      await probeEnd;
      const probeText = turnText(await readTurns(runtime.httpUrl, missionId));
      expect(probeText).toContain("MCP_SERVERS:");
      const mcpServers = JSON.parse(
        probeText
          .slice(probeText.indexOf("MCP_SERVERS:") + "MCP_SERVERS:".length)
          .split("\n")[0] ?? "[]"
      ) as {
        type: string;
        name: string;
        url: string;
        headers: { name: string; value: string }[];
      }[];
      expect(mcpServers).toHaveLength(1);
      expect(mcpServers[0]?.name).toBe("sakti");
      expect(mcpServers[0]?.type).toBe("http");
      expect(mcpServers[0]?.url).toBe(`${runtime.httpUrl}/mcp`);
      expect(mcpServers[0]?.headers).toStrictEqual([
        { name: "x-sakti-token", value: "test-token" },
        { name: "x-sakti-workspace-id", value: missionId },
      ]);

      // specify → Approve to Build gate (persisted, replayed over HTTP).
      const toBuild = await mcpCall(
        runtime.httpUrl,
        missionId,
        "transition_mission",
        {
          specSummary:
            "Split compaction noise into one divider.\nmock_review:issues-then-pass",
          to: "build",
        }
      );
      expect(toBuild.isError).toBe(false);
      const gated = await readMission(runtime.httpUrl, missionId);
      expect(gated.status).toBe("todo");
      expect(gated.phase).toBe("specify");
      expect(gated.specSummary).toContain("Split compaction noise");
      expect(gated.pendingApproval).toMatchObject({
        branchName: "sakti/timeline-divider",
        kind: "approve_build",
      });

      // Approve to Build advances to In Progress and starts the build turn.
      const buildEnd = waitForTurnEnd(collector, missionId);
      const approved = await postMissionAction(
        runtime.httpUrl,
        missionId,
        "approve-build"
      );
      expect(approved.status).toBe(200);
      const building = await readMission(runtime.httpUrl, missionId);
      expect(building.status).toBe("in_progress");
      expect(building.phase).toBe("build");
      expect(building.pendingApproval).toBeNull();
      await buildEnd;

      // Commit work on the Mission branch so review has a real diff.
      const worktreePath = building.worktreePath ?? "";
      fs.writeFileSync(
        path.join(worktreePath, "divider.ts"),
        "export const divider = true;\n"
      );
      git(worktreePath, ["add", "."]);
      git(worktreePath, ["commit", "-q", "-m", "add divider"]);

      // review (round 1) reports issues and loops back into build.
      await mcpCall(runtime.httpUrl, missionId, "transition_mission", {
        to: "review",
      });
      const afterReview1 = await waitForMission(
        runtime.httpUrl,
        missionId,
        (mission) => mission.phase === "build" && mission.reviewRound === 1,
        "review round 1 findings loop"
      );
      expect(afterReview1.status).toBe("in_progress");

      // The findings loop ran in the Mission workspace with the review text.
      const buildTurn = await waitForLatestTurnSettled(
        runtime.httpUrl,
        missionId,
        "findings build turn"
      );
      expect(buildTurn.userText).toContain("Adversarial review findings");
      expect(buildTurn.userText).toContain("src/app.ts:42");

      // Round 2 passes: the Mission lands in review with a fresh session.
      await mcpCall(runtime.httpUrl, missionId, "transition_mission", {
        to: "review",
      });
      const reviewed = await waitForMission(
        runtime.httpUrl,
        missionId,
        (mission) => mission.phase === "review" && mission.reviewRound === 2,
        "review round 2 pass"
      );
      expect(reviewed.status).toBe("in_review");
      expect(reviewed.phase).toBe("review");
      expect(reviewed.reviewRound).toBe(2);

      const reviewTurns = await readTurns(runtime.httpUrl, missionId);
      const reviewText = reviewTurns
        .filter((turn) => turn.userText.includes("Adversarial Review agent"))
        .map((turn) =>
          turn.blocks
            .map((block) =>
              block.payload.kind === "text" ? block.payload.text : ""
            )
            .join("")
        )
        .join("\n");
      expect(reviewText).toContain("REVIEW_VERDICT");
      // Fresh subprocess: its prompt counter restarted at 1 and no build
      // transcript (handoff) leaked into the reviewer's prompt.
      expect(reviewText).toContain("SESSION_PROMPT_COUNT:1");
      const reviewPrompts = reviewTurns
        .filter((turn) => turn.userText.includes("Adversarial Review agent"))
        .map((turn) => turn.userText);
      expect(reviewPrompts).toHaveLength(2);
      for (const prompt of reviewPrompts) {
        expect(prompt).not.toContain("Previous conversation context");
        expect(prompt).toContain("Diff against the base branch");
        expect(prompt).toContain("Spec the build was supposed to satisfy");
      }

      // Complete & Merge fast-forwards the branch into main and drops the
      // worktree, keeping the Mission transcript readable.
      const merged = await postMissionAction(
        runtime.httpUrl,
        missionId,
        "complete-merge"
      );
      expect(merged.status).toBe(200);
      const done = await readMission(runtime.httpUrl, missionId);
      expect(done.status).toBe("done");
      expect(done.phase).toBe("done");
      expect(fs.existsSync(worktreePath)).toBe(false);
      expect(fs.existsSync(path.join(root, "divider.ts"))).toBe(true);

      // Archive keeps the branch ref and the SQLite transcript.
      const archived = await postMissionAction(
        runtime.httpUrl,
        missionId,
        "archive"
      );
      expect(archived.status).toBe(200);
      const archivedRow = await readMission(runtime.httpUrl, missionId);
      expect(archivedRow.status).toBe("archived");
      expect(
        git(root, [
          "rev-parse",
          "--verify",
          "refs/heads/sakti/timeline-divider",
        ]).trim()
      ).toHaveLength(40);
      expect(
        (await readTurns(runtime.httpUrl, missionId)).length
      ).toBeGreaterThan(0);
    } finally {
      ws.close();
      await runtime.stop();
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});

describe("Mission merge conflicts", () => {
  it("aborts the merge on conflict, stays in review, and runs one worktree recovery turn", async () => {
    const dir = makeTempDir("sakti-mission-conflict-");
    const runtime = await startTestRuntime(dir);
    const ws = await openWs(
      `${runtime.httpUrl.replace("http", "ws")}/ws?token=test-token`
    );
    const collector = collectEvents(ws);
    try {
      const root = makeProjectRepo(dir);
      const project = await registerProject(runtime.httpUrl, root);
      const planId = `${project.id}:plan`;

      const specifyWaiter = collector.next(
        (event) =>
          event.type === "turn.end" && event.workspaceId === "repo:readme-hero",
        "specify turn.end"
      );
      await mcpCall(runtime.httpUrl, planId, "create_mission", {
        goal: "Rewrite the README hero",
        name: "README Hero",
      });
      await specifyWaiter;
      const missionId = findMission(
        await readProject(runtime.httpUrl, project.id),
        "README Hero"
      ).id;

      await mcpCall(runtime.httpUrl, missionId, "transition_mission", {
        specSummary: "Rewrite README.md.\nmock_review:pass",
        to: "build",
      });
      const buildEnd = waitForTurnEnd(collector, missionId);
      await postMissionAction(runtime.httpUrl, missionId, "approve-build");
      await buildEnd;
      const building = await readMission(runtime.httpUrl, missionId);

      // Conflicting edits on the same file/lines in branch and base.
      const worktreePath = building.worktreePath ?? "";
      fs.writeFileSync(path.join(worktreePath, "README.md"), "mission hero\n");
      git(worktreePath, ["add", "."]);
      git(worktreePath, ["commit", "-q", "-m", "mission readme"]);
      fs.writeFileSync(path.join(root, "README.md"), "main hero\n");
      git(root, ["add", "."]);
      git(root, ["commit", "-q", "-m", "main readme"]);

      const reviewEnd = waitForTurnEnd(collector, missionId);
      await mcpCall(runtime.httpUrl, missionId, "transition_mission", {
        to: "review",
      });
      await reviewEnd;
      expect((await readMission(runtime.httpUrl, missionId)).status).toBe(
        "in_review"
      );
      collector.events.length = 0;

      // The conflicting merge must leave `main` pristine.
      const recoveryStart = collector.next(
        (event) =>
          event.type === "workspace.status" &&
          event.workspaceId === missionId &&
          event.status === "streaming",
        "recovery turn started"
      );
      const conflictResponse = await postMissionAction(
        runtime.httpUrl,
        missionId,
        "complete-merge"
      );
      expect(conflictResponse.status).toBe(200);
      const conflictBody = conflictResponse.body as {
        mission: WorkspaceRowDto;
        conflict: { message: string; conflicts: string[] } | null;
      };
      expect(conflictBody.conflict?.conflicts).toStrictEqual(["README.md"]);
      expect(conflictBody.conflict?.message).toContain("merge conflict");
      expect(conflictBody.mission.status).toBe("in_review");
      expect(conflictBody.mission.phase).toBe("review");

      await recoveryStart;
      expect(git(root, ["status", "--porcelain"]).trim()).toBe("");
      expect(
        (() => {
          try {
            git(root, ["rev-parse", "--verify", "MERGE_HEAD"]);
            return true;
          } catch {
            return false;
          }
        })()
      ).toBe(false);
      expect(fs.readFileSync(path.join(root, "README.md"), "utf8")).toBe(
        "main hero\n"
      );

      // One recovery turn inside the Mission worktree (not the root).
      const recoveryTurns = await readTurns(runtime.httpUrl, missionId);
      expect(recoveryTurns.at(-1)?.userText).toContain(
        "repairing a failed merge of sakti/readme-hero into main"
      );
      expect(recoveryTurns.at(-1)?.userText).toContain("README.md");
      expect(
        collector.events.filter((event) => event.type === "turn.ack")
      ).toHaveLength(1);

      // Mark Done without merging keeps the worktree and the branch.
      const markDone = await postMissionAction(
        runtime.httpUrl,
        missionId,
        "mark-done"
      );
      expect(markDone.status).toBe(200);
      const marked = await readMission(runtime.httpUrl, missionId);
      expect(marked.status).toBe("done");
      expect(marked.branch).toBe("sakti/readme-hero");
      expect(fs.existsSync(worktreePath)).toBe(true);

      const archive = await postMissionAction(
        runtime.httpUrl,
        missionId,
        "archive"
      );
      expect(archive.status).toBe(200);
      expect(fs.existsSync(worktreePath)).toBe(false);
      expect(
        git(root, [
          "rev-parse",
          "--verify",
          "refs/heads/sakti/readme-hero",
        ]).trim()
      ).toHaveLength(40);
    } finally {
      ws.close();
      await runtime.stop();
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});
