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
  WorkspaceBranchesDto,
  WorkspaceRowDto,
  WorkspaceSpecFilesDto,
} from "../protocol.ts";
import { startRuntime } from "../runtime.ts";
import type { RuntimeHandle } from "../runtime.ts";

const HARNESS_SCRIPT_PATH = path.resolve(
  import.meta.dirname,
  "../harness/mock-acp-harness.ts"
);

const AUTH = { authorization: "Bearer test-token" };

const git = (cwd: string, args: readonly string[]): string =>
  execFileSync("git", [...args], { cwd, encoding: "utf-8" });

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
    {
      headers: AUTH,
    }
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
      verifyRound: last.verifyRound,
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
  route: string,
  body?: unknown
): Promise<{ status: number; body: unknown }> => {
  const response = await fetch(
    `${httpUrl}/workspaces/${encodeURIComponent(workspaceId)}/${route}`,
    {
      ...(body === undefined ? {} : { body: JSON.stringify(body) }),
      headers:
        body === undefined
          ? AUTH
          : { ...AUTH, "content-type": "application/json" },
      method: "POST",
    }
  );
  const text = await response.text();
  return {
    body: text.length === 0 ? null : (JSON.parse(text) as unknown),
    status: response.status,
  };
};

const approveMissionProposal = async (
  httpUrl: string,
  planId: string
): Promise<WorkspaceRowDto> => {
  const res = await postMissionAction(httpUrl, planId, "approve-mission");
  if (res.status !== 200) {
    throw new Error(
      `approve-mission failed (${res.status}): ${JSON.stringify(res.body)}`
    );
  }
  return (res.body as { mission: WorkspaceRowDto }).mission;
};

const readTurns = async (
  httpUrl: string,
  workspaceId: string
): Promise<readonly TurnSummaryDto[]> => {
  const response = await fetch(
    `${httpUrl}/workspaces/${encodeURIComponent(workspaceId)}/turns`,
    {
      headers: AUTH,
    }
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
        code: -32_601,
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
        "explore",
      ]);

      // A Mission session gets only its own lifecycle tool. The specify turn
      // starts in parallel, so watch for its end before delegating.
      const collector = collectEvents(ws);
      const specifyEnd = collector.next(
        (event) =>
          event.type === "turn.end" && event.workspaceId === "repo:scope-probe",
        "specify turn.end"
      );
      const proposal = await mcpCall(
        runtime.httpUrl,
        planId,
        "create_mission",
        {
          goal: "Scope probe mission",
          name: "Scope probe",
        }
      );
      expect(proposal.isError).toBe(false);
      expect(proposal.text).toContain("awaiting_approval");
      // Before user confirmation, no Mission row or worktree exists yet.
      const beforeApprove = await readProject(runtime.httpUrl, project.id);
      expect(
        beforeApprove.workspaces.filter((w) => w.kind === "mission")
      ).toHaveLength(0);
      expect(
        beforeApprove.workspaces.find((w) => w.id === planId)?.pendingApproval
      ).toMatchObject({
        branchPreview: "sakti/scope-probe",
        goal: "Scope probe mission",
        kind: "approve_mission",
        name: "Scope probe",
      });

      const missionRow = await approveMissionProposal(runtime.httpUrl, planId);
      expect(missionRow.name).toBe("Scope probe");
      expect(await mcpTools(runtime.httpUrl, missionRow.id)).toStrictEqual([
        "transition_mission",
        "launch_workers",
        "message_worker",
        "manage_task",
        "orchestration_status",
        "explore",
      ]);

      // Plan cannot transition a Mission, and a Mission cannot delegate.
      const planTransition = await mcpCall(
        runtime.httpUrl,
        planId,
        "transition_mission",
        {
          to: "build",
        }
      );
      expect(planTransition.isError).toBe(true);
      expect(planTransition.text).toContain(
        "not available to a plan workspace"
      );
      const missionDelegate = await mcpCall(
        runtime.httpUrl,
        missionRow.id,
        "create_mission",
        {
          goal: "nope",
          name: "nope",
        }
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

      // Staging a Mission proposal does not touch git worktrees until approved,
      // and dismissing it clears the Plan gate cleanly.
      const dismissedProposal = await mcpCall(
        runtime.httpUrl,
        planId,
        "create_mission",
        {
          goal: "Should not be created",
          name: "Dismiss Me",
        }
      );
      expect(dismissedProposal.isError).toBe(false);
      expect(
        fs.existsSync(
          path.join(runtime.worktreesRoot, project.id, "dismiss-me")
        )
      ).toBe(false);
      const dismissed = await postMissionAction(
        runtime.httpUrl,
        planId,
        "dismiss-mission"
      );
      expect(dismissed.status).toBe(200);
      expect(
        (await readProject(runtime.httpUrl, project.id)).workspaces.find(
          (w) => w.id === planId
        )?.pendingApproval
      ).toBeNull();

      const created = await mcpCall(runtime.httpUrl, planId, "create_mission", {
        goal: "Add the worktree plumbing",
        name: "Worktree Plumbing",
      });
      expect(created.isError).toBe(false);
      expect(
        fs.existsSync(
          path.join(runtime.worktreesRoot, project.id, "worktree-plumbing")
        )
      ).toBe(false);

      const mission = await approveMissionProposal(runtime.httpUrl, planId);
      const project2 = await readProject(runtime.httpUrl, project.id);
      expect(
        project2.workspaces.find((w) => w.id === planId)?.pendingApproval
      ).toBeNull();
      expect(mission.status).toBe("todo");
      expect(mission.phase).toBe("specify");
      expect(mission.goal).toBe("Add the worktree plumbing");
      expect(mission.branch).toBe("sakti/worktree-plumbing");
      expect(mission.baseBranch).toBe("main");
      expect(mission.verifyRound).toBe(0);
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
      await approveMissionProposal(runtime.httpUrl, planId);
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
      const agyMission = await approveMissionProposal(runtime.httpUrl, planId);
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
        {
          goal: "no head",
          name: "No Head",
        }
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
      await approveMissionProposal(runtime.httpUrl, planId);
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

      // An unknown execution mode is a 400 and leaves the gate intact; `seq`
      // then starts the build.
      const unknownMode = await postMissionAction(
        runtime.httpUrl,
        missionId,
        "approve-build",
        {
          mode: "unknown",
        }
      );
      expect(unknownMode.status).toBe(400);

      // Approve to Build advances to In Progress and starts the build turn.
      const buildEnd = waitForTurnEnd(collector, missionId);
      const approved = await postMissionAction(
        runtime.httpUrl,
        missionId,
        "approve-build",
        {
          mode: "seq",
        }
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
        to: "verify",
      });
      const afterReview1 = await waitForMission(
        runtime.httpUrl,
        missionId,
        (mission) => mission.phase === "build" && mission.verifyRound === 1,
        "verify round 1 findings loop"
      );
      expect(afterReview1.status).toBe("in_progress");

      // The findings loop ran in the Mission workspace with the review text.
      const buildTurn = await waitForLatestTurnSettled(
        runtime.httpUrl,
        missionId,
        "findings build turn"
      );
      expect(buildTurn.userText).toContain("Adversarial Review findings");
      expect(buildTurn.userText).toContain("src/app.ts:42");

      // Round 2 passes: the Mission lands in review with a fresh session.
      await mcpCall(runtime.httpUrl, missionId, "transition_mission", {
        to: "verify",
      });
      const reviewed = await waitForMission(
        runtime.httpUrl,
        missionId,
        (mission) => mission.phase === "verify" && mission.verifyRound === 2,
        "verify round 2 pass"
      );
      expect(reviewed.status).toBe("in_review");
      expect(reviewed.phase).toBe("verify");
      expect(reviewed.verifyRound).toBe(2);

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
      expect(reviewText).toContain("VERIFY_VERDICT");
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

describe("Max Parallel · Contract-First", () => {
  it("freezes contracts, nudges a silent Leader once, then auto-commits and fans out the Work Slices", async () => {
    const dir = makeTempDir("sakti-mission-contract-freeze-");
    const runtime = await startTestRuntime(dir);
    const ws = await openWs(
      `${runtime.httpUrl.replace("http", "ws")}/ws?token=test-token`
    );
    const collector = collectEvents(ws);

    /** Polls the Mission's turns until one whose prompt contains `needle` settles. */
    const waitForSettledTurn = async (
      workspaceId: string,
      needle: string,
      label: string
    ): Promise<TurnSummaryDto> => {
      const deadline = Date.now() + 10_000;
      while (Date.now() < deadline) {
        const match = (await readTurns(runtime.httpUrl, workspaceId)).find(
          (turn) =>
            turn.status !== "streaming" && turn.userText.includes(needle)
        );
        if (match !== undefined) {
          return match;
        }
        await new Promise((resolve) => setTimeout(resolve, 25));
      }
      throw new Error(`timed out waiting for ${label}`);
    };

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
      await mcpCall(runtime.httpUrl, planId, "create_mission", {
        goal: "Split the ledger feature across DB and API slices",
        name: "Ledger Split",
      });
      await approveMissionProposal(runtime.httpUrl, planId);
      await createdWaiter;
      const missionId = findMission(
        await readProject(runtime.httpUrl, project.id),
        "Ledger Split"
      ).id;
      await waitForLatestTurnSettled(
        runtime.httpUrl,
        missionId,
        "specify turn"
      );
      collector.events.length = 0;

      // Specify hands back two independent Work Slices with owned paths + todos.
      const toBuild = await mcpCall(
        runtime.httpUrl,
        missionId,
        "transition_mission",
        {
          edges: [],
          specSummary: "Split the ledger feature into a DB and an API slice.",
          tasks: [
            {
              description: "Add the ledger table and migration.",
              key: "db",
              ownedPaths: ["db"],
              title: "DB schema",
              todos: ["Add the table", "Add the migration"],
            },
            {
              description: "Expose the ledger routes.",
              key: "api",
              ownedPaths: ["api"],
              title: "API routes",
              todos: ["Add the route"],
            },
          ],
          to: "build",
        }
      );
      expect(toBuild.isError).toBe(false);

      // Max Parallel parks the DAG and runs a Contract Freeze turn first.
      const approved = await postMissionAction(
        runtime.httpUrl,
        missionId,
        "approve-build",
        {
          mode: "max",
        }
      );
      expect(approved.status).toBe(200);
      const building = await readMission(runtime.httpUrl, missionId);
      expect(building.phase).toBe("build");
      expect(building.status).toBe("in_progress");
      expect(building.pendingApproval).toBeNull();
      const worktreePath = building.worktreePath ?? "";
      expect(worktreePath.length).toBeGreaterThan(0);
      // Nothing was fanned out yet: no worker branch was cut before the freeze.
      expect(git(worktreePath, ["branch", "--list"])).not.toContain("sakti/w/");

      const freezeTurn = await waitForSettledTurn(
        missionId,
        "Contract Freeze",
        "contract freeze turn"
      );
      expect(freezeTurn.userText).toContain("launch_workers");
      expect(freezeTurn.userText).toContain("`db`");
      expect(freezeTurn.userText).toContain("`api`");
      expect(freezeTurn.userText).toContain("Add the migration");

      // The Leader answered without `launch_workers`, so it is nudged once.
      const nudgeTurn = await waitForSettledTurn(
        missionId,
        "ended without calling `launch_workers`",
        "contract freeze nudge"
      );
      expect(nudgeTurn.userText).toContain("launch_workers");
      expect((await readMission(runtime.httpUrl, missionId)).phase).toBe(
        "build"
      );
      await new Promise((resolve) => setTimeout(resolve, 300));
      expect(
        (await readTurns(runtime.httpUrl, missionId)).filter((turn) =>
          turn.userText.includes("ended without calling `launch_workers`")
        )
      ).toHaveLength(1);

      // A dirty contract file is left uncommitted on purpose: `launch_workers`
      // must commit it before any worker worktree is cut.
      fs.writeFileSync(
        path.join(worktreePath, "contracts.ts"),
        "export interface LedgerRow {\n  readonly id: string;\n}\n"
      );

      const orchestrationWaiter = collector.next(
        (event) =>
          event.type === "mission.orchestration.updated" &&
          event.workspaceId === missionId &&
          event.snapshot.nodes.some(
            (node) => node.workerWorkspaceId !== undefined
          ),
        "mission.orchestration.updated with a launched worker",
        10_000
      );
      const launched = await mcpCall(
        runtime.httpUrl,
        missionId,
        "launch_workers",
        {
          contractFiles: ["contracts.ts"],
          contractSummary:
            "`LedgerRow` is the frozen contract every slice follows.",
        }
      );
      expect(launched.isError).toBe(false);
      const result = JSON.parse(launched.text) as {
        commitSha: string;
        committed: boolean;
        runId: string;
        taskCount: number;
      };
      expect(result.committed).toBe(true);
      expect(result.taskCount).toBe(2);
      expect(result.runId.length).toBeGreaterThan(0);

      // The frozen contracts are on the Mission branch, and the tree is clean.
      expect(git(worktreePath, ["log", "-1", "--format=%s"]).trim()).toBe(
        "chore: freeze contract interfaces"
      );
      expect(git(worktreePath, ["status", "--porcelain"]).trim()).toBe("");
      expect(
        git(worktreePath, ["show", "--name-only", "--format=", "HEAD"])
          .trim()
          .split("\n")
      ).toContain("contracts.ts");

      // The augmented `max` graph starts from the frozen commit: both slices
      // plus the trailing `wire-integrate`, with a live worker attached.
      const orchestration = await orchestrationWaiter;
      const snapshot =
        orchestration.type === "mission.orchestration.updated"
          ? orchestration.snapshot
          : null;
      expect(snapshot?.mode).toBe("max");
      const titles = (snapshot?.nodes ?? []).map((node) => node.title);
      expect(titles).toStrictEqual(
        expect.arrayContaining(["DB schema", "API routes", "Wire · Integrate"])
      );
      expect(
        (snapshot?.nodes ?? []).some(
          (node) => node.workerWorkspaceId !== undefined
        )
      ).toBe(true);

      // Pending max-build state is consumed: a second launch is refused.
      const again = await mcpCall(
        runtime.httpUrl,
        missionId,
        "launch_workers",
        {
          contractSummary: "duplicate",
        }
      );
      expect(again.isError).toBe(true);
      expect(again.text).toContain("already has a max orchestration run");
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
      await approveMissionProposal(runtime.httpUrl, planId);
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
        to: "verify",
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
      expect(conflictBody.mission.phase).toBe("verify");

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
      expect(fs.readFileSync(path.join(root, "README.md"), "utf-8")).toBe(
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

describe("Agent role directives & MCP tool contracts", () => {
  it("frames Plan with a read-only + create_mission directive on vibe-acp and _meta systemPrompt on antigravity", async () => {
    const dir = makeTempDir("sakti-role-directives-");
    const runtime = await startTestRuntime(dir);
    const ws = await openWs(
      `${runtime.httpUrl.replace("http", "ws")}/ws?token=test-token`
    );
    const collector = collectEvents(ws);
    try {
      const root = makeProjectRepo(dir);
      const project = await registerProject(runtime.httpUrl, root);
      const planId = `${project.id}:plan`;

      // 1. Fresh vibe-acp Plan turn receives the Plan directive + MCP tool instructions,
      // while SQLite stores only the user's raw text.
      const turn1End = collector.next(
        (event) => event.type === "turn.end" && event.workspaceId === planId,
        "plan turn 1 end"
      );
      ws.send(
        JSON.stringify({
          text: "please inspect and plan removing ripwire",
          type: "chat.send",
          workspaceId: planId,
        })
      );
      await turn1End;
      const turns1 = await readTurns(runtime.httpUrl, planId);
      expect(turns1[0]?.userText).toBe(
        "please inspect and plan removing ripwire"
      );
      const echoed1 = turnText(turns1);
      expect(echoed1).toContain("# Role Directive: Plan Agent");
      expect(echoed1).toContain("NEVER edit, write, create, or delete files");
      expect(echoed1).toContain("Editable Plan Whitelist");
      expect(echoed1).toContain("AGENTS.md");
      expect(echoed1).toContain(".agents/**");
      expect(echoed1).toContain("PRODUCT.md");
      expect(echoed1).toContain("DESIGN.md");
      expect(echoed1).toContain(
        "Editable Plan Whitelist (onboarding & planning docs only)"
      );
      expect(echoed1).toContain("Skill Placement Rule");
      expect(echoed1).toContain("full");
      expect(echoed1).toContain("hotfix");
      expect(echoed1).toContain("create_mission");
      expect(echoed1).toContain("list_missions");
      expect(echoed1).toContain("get_mission");
      expect(echoed1).toContain(
        "Current user message:\nplease inspect and plan removing ripwire"
      );

      // 2. Follow-up turn on the same open vibe-acp session does not duplicate the directive.
      const turn2End = collector.next(
        (event) => event.type === "turn.end" && event.workspaceId === planId,
        "plan turn 2 end"
      );
      ws.send(
        JSON.stringify({
          text: "follow up question",
          type: "chat.send",
          workspaceId: planId,
        })
      );
      await turn2End;
      const turns2 = await readTurns(runtime.httpUrl, planId);
      const echoed2 =
        turns2
          .at(-1)
          ?.blocks.map((b) => JSON.stringify(b.payload))
          .join("\n") ?? "";
      expect(echoed2).toContain("Echo: follow up question");
      expect(echoed2).not.toContain("# Role Directive: Plan Agent");

      // 3. Switching to antigravity delivers the Plan directive via _meta.systemPrompt.append.
      ws.send(
        JSON.stringify({
          harnessId: "antigravity",
          type: "workspace.setHarness",
          workspaceId: planId,
        })
      );
      await collector.next(
        (event) =>
          event.type === "workspace.config" &&
          event.workspaceId === planId &&
          event.harnessId === "antigravity",
        "antigravity switch config"
      );
      const turn3End = collector.next(
        (event) => event.type === "turn.end" && event.workspaceId === planId,
        "plan turn 3 end"
      );
      ws.send(
        JSON.stringify({
          text: "meta_probe",
          type: "chat.send",
          workspaceId: planId,
        })
      );
      await turn3End;
      const turns3 = await readTurns(runtime.httpUrl, planId);
      const echoed3 =
        turns3
          .at(-1)
          ?.blocks.map((b) => JSON.stringify(b.payload))
          .join("\n") ?? "";
      expect(echoed3).toContain("SYSTEM_PROMPT_APPEND:");
      expect(echoed3).toContain("# Role Directive: Plan Agent");
    } finally {
      ws.close();
      await runtime.stop();
      fs.rmSync(dir, { recursive: true, force: true });
    }
  }, 20_000);

  it("supports hotfix workflow fast-path Specify and hotfix-to-full escalation via transition_mission", async () => {
    const dir = makeTempDir("sakti-workflow-tier-");
    const runtime = await startTestRuntime(dir);
    const ws = await openWs(
      `${runtime.httpUrl.replace("http", "ws")}/ws?token=test-token`
    );
    const collector = collectEvents(ws);
    try {
      const root = makeProjectRepo(dir);
      const project = await registerProject(runtime.httpUrl, root);
      const planId = `${project.id}:plan`;

      const invalidWorkflow = await mcpCall(
        runtime.httpUrl,
        planId,
        "create_mission",
        {
          goal: "Fix edge case",
          name: "Bad Workflow",
          workflow: "yolo",
        }
      );
      expect(invalidWorkflow.isError).toBe(true);

      const proposal = await mcpCall(
        runtime.httpUrl,
        planId,
        "create_mission",
        {
          goal: "Fix null pointer in parser",
          name: "Parser Null Fix",
          workflow: "hotfix",
        }
      );
      expect(proposal.isError).toBe(false);

      const beforeApprove = await readProject(runtime.httpUrl, project.id);
      const pending = beforeApprove.workspaces.find(
        (w) => w.id === planId
      )?.pendingApproval;
      expect(
        pending?.kind === "approve_mission" ? pending.workflow : undefined
      ).toBe("hotfix");

      const specifyEnd = collector.next(
        (event) =>
          event.type === "turn.end" &&
          event.workspaceId === "repo:parser-null-fix",
        "hotfix specify turn.end"
      );
      const mission = await approveMissionProposal(runtime.httpUrl, planId);
      expect(mission.workflow).toBe("hotfix");
      await specifyEnd;

      const specifyText = turnText(
        await readTurns(runtime.httpUrl, mission.id)
      );
      expect(specifyText).toContain("Workflow: hotfix");
      expect(specifyText).toContain("hotfix` — autonomous fast path");
      expect(specifyText).toContain("Worker Handoff Reality (CRITICAL)");
      expect(specifyText).toContain("Exhaustive Coupling Inventory");

      // Escalate hotfix -> full when Specify discovers a spec/behavior change.
      const escalated = await mcpCall(
        runtime.httpUrl,
        mission.id,
        "transition_mission",
        {
          specSummary: "# Expanded Spec\n\nNeeds full behavior review.",
          to: "build",
          workflow: "full",
        }
      );
      expect(escalated.isError).toBe(false);
      expect((await readMission(runtime.httpUrl, mission.id)).workflow).toBe(
        "full"
      );
    } finally {
      ws.close();
      await runtime.stop();
      fs.rmSync(dir, { recursive: true, force: true });
    }
  }, 20_000);

  it("lists local branches and allows overriding approve-mission baseBranch", async () => {
    const dir = makeTempDir("sakti-branch-select-");
    const runtime = await startTestRuntime(dir);
    try {
      const root = makeProjectRepo(dir);
      git(root, ["checkout", "-q", "-b", "feature/alt"]);
      fs.writeFileSync(path.join(root, "alt.txt"), "from alt\n");
      git(root, ["add", "alt.txt"]);
      git(root, ["commit", "-q", "-m", "alt commit"]);
      git(root, ["checkout", "-q", "main"]);

      const project = await registerProject(runtime.httpUrl, root);
      const planId = `${project.id}:plan`;

      const branchesResponse = await fetch(
        `${runtime.httpUrl}/workspaces/${encodeURIComponent(planId)}/branches`,
        { headers: AUTH }
      );
      expect(branchesResponse.status).toBe(200);
      const branchesDto =
        (await branchesResponse.json()) as WorkspaceBranchesDto;
      expect(branchesDto.currentBranch).toBe("main");
      expect(branchesDto.branches).toContain("main");
      expect(branchesDto.branches).toContain("feature/alt");

      const proposal = await mcpCall(
        runtime.httpUrl,
        planId,
        "create_mission",
        {
          goal: "Branch off alt",
          name: "Alt Branch Mission",
        }
      );
      expect(proposal.isError).toBe(false);

      const unknownBase = await postMissionAction(
        runtime.httpUrl,
        planId,
        "approve-mission",
        {
          baseBranch: "does-not-exist",
        }
      );
      expect(unknownBase.status).toBe(400);

      const approved = await postMissionAction(
        runtime.httpUrl,
        planId,
        "approve-mission",
        {
          baseBranch: "feature/alt",
        }
      );
      expect(approved.status).toBe(200);
      const { mission } = approved.body as { mission: WorkspaceRowDto };
      expect(mission.baseBranch).toBe("feature/alt");
      expect(mission.worktreePath).toBeTruthy();
      expect(fs.existsSync(path.join(mission.worktreePath!, "alt.txt"))).toBe(
        true
      );
    } finally {
      await runtime.stop();
      fs.rmSync(dir, { recursive: true, force: true });
    }
  }, 20_000);
});

describe("Mission spec files route", () => {
  it("serves the .md spec files discovered in the Mission worktree", async () => {
    const dir = makeTempDir("sakti-spec-files-");
    const runtime = await startTestRuntime(dir);
    try {
      const root = makeProjectRepo(dir);
      const project = await registerProject(runtime.httpUrl, root);
      const planId = `${project.id}:plan`;

      const proposal = await mcpCall(
        runtime.httpUrl,
        planId,
        "create_mission",
        {
          goal: "Write specs as multiple Markdown files",
          name: "Spec Files Mission",
        }
      );
      expect(proposal.isError).toBe(false);

      const mission = await approveMissionProposal(runtime.httpUrl, planId);
      expect(mission.worktreePath).toBeTruthy();
      const worktreePath = mission.worktreePath ?? "";
      const slug = mission.id.slice(mission.id.indexOf(":") + 1);
      expect(slug.length).toBeGreaterThan(0);

      const specDir = path.join(worktreePath, ".agents", "missions", slug);
      fs.mkdirSync(path.join(specDir, "tickets"), { recursive: true });
      fs.writeFileSync(path.join(specDir, "spec.md"), "# spec\n");
      fs.writeFileSync(path.join(specDir, "Plan.md"), "# plan\n");
      fs.writeFileSync(path.join(specDir, "tickets", "01-db.md"), "# db\n");
      fs.writeFileSync(path.join(specDir, "notes.txt"), "ignored\n");

      const response = await fetch(
        `${runtime.httpUrl}/workspaces/${encodeURIComponent(mission.id)}/spec-files`,
        { headers: AUTH }
      );
      expect(response.status).toBe(200);
      expect(response.headers.get("access-control-allow-origin")).toBe("*");
      const dto = (await response.json()) as WorkspaceSpecFilesDto;
      expect(dto.dir).toBe(`.agents/missions/${slug}`);
      expect(dto.files.map((file) => file.path)).toStrictEqual([
        "Plan.md",
        "spec.md",
        "tickets/01-db.md",
      ]);
      expect(dto.files[0]?.content).toBe("# plan\n");
      expect(dto.files.at(-1)?.content).toBe("# db\n");

      const unknown = await fetch(
        `${runtime.httpUrl}/workspaces/${encodeURIComponent(`${project.id}:nope`)}/spec-files`,
        { headers: AUTH }
      );
      expect(unknown.status).toBe(404);
    } finally {
      await runtime.stop();
      fs.rmSync(dir, { recursive: true, force: true });
    }
  }, 20_000);
});

describe("Onboarding Mission", () => {
  it('runs on a greenfield root without git, completes via transition_mission({ to: "done" }), archives safely, and stays idempotent', async () => {
    const dir = makeTempDir("sakti-onboarding-mission-");
    const runtime = await startTestRuntime(dir);
    const ws = await openWs(
      `${runtime.httpUrl.replace("http", "ws")}/ws?token=test-token`
    );
    const collector = collectEvents(ws);
    try {
      // Greenfield: a plain folder with no git repository and no commit.
      const root = path.join(dir, "greenfield");
      fs.mkdirSync(root);
      fs.writeFileSync(path.join(root, "README.md"), "# fresh project\n");
      const project = await registerProject(runtime.httpUrl, root);
      const planId = `${project.id}:plan`;
      const onboardingId = `${project.id}:project-onboarding`;

      const streaming = collector.next(
        (event) =>
          event.type === "workspace.status" &&
          event.workspaceId === onboardingId &&
          event.status === "streaming",
        "onboarding turn streaming"
      );
      const started = await postMissionAction(
        runtime.httpUrl,
        planId,
        "start-onboarding"
      );
      expect(started.status).toBe(200);
      const { mission } = started.body as { mission: WorkspaceRowDto };
      expect(mission.id).toBe(onboardingId);
      expect(mission.kind).toBe("mission");
      expect(mission.name).toBe("Project Onboarding");
      expect(mission.phase).toBe("onboarding");
      expect(mission.workflow).toBe("onboarding");
      expect(mission.status).toBe("in_progress");
      expect(mission.worktreePath).toBeNull();
      // No git repository yet: the branch falls back to `main`.
      expect(mission.branch).toBe("main");
      expect(mission.baseBranch).toBe("main");

      await streaming;
      expect(
        collector.events.some(
          (event) =>
            event.type === "projects.changed" &&
            event.reason === "mission_created" &&
            event.workspaceId === onboardingId
        )
      ).toBe(true);

      await waitForLatestTurnSettled(
        runtime.httpUrl,
        onboardingId,
        "onboarding turn"
      );
      const onboardingText = turnText(
        await readTurns(runtime.httpUrl, onboardingId)
      );
      expect(onboardingText).toContain("# Role Directive: Onboarding Agent");
      expect(onboardingText).toContain("Workflow: onboarding");
      expect(onboardingText).toContain("greenfield");
      expect(onboardingText).toContain(".agents/skills/");
      expect(onboardingText).toContain("Markdown checklist");
      expect(onboardingText).toContain("never use `ask_question`");
      expect(onboardingText).toContain("AGENTS.md");
      expect(onboardingText).toContain(".agents/scripts.json");
      expect(onboardingText).toContain('transition_mission({ "to": "done"');

      // Idempotent while the onboarding Mission is active: no duplicate row.
      const again = await postMissionAction(
        runtime.httpUrl,
        planId,
        "start-onboarding"
      );
      expect(again.status).toBe(200);
      expect((again.body as { mission: WorkspaceRowDto }).mission.id).toBe(
        onboardingId
      );
      expect(
        (await readProject(runtime.httpUrl, project.id)).workspaces.filter(
          (workspace) => workspace.kind === "mission"
        )
      ).toHaveLength(1);

      const completed = await mcpCall(
        runtime.httpUrl,
        onboardingId,
        "transition_mission",
        {
          summary:
            "## Project setup\n\n- `git init` + initial commit on `main`\n- wrote `AGENTS.md`\n- declared `.agents/scripts.json` (`check`, `test`)\n- Build skills: `test-driven-development`",
          to: "done",
        }
      );
      expect(completed.isError).toBe(false);
      const gatedOnboarding = await readMission(runtime.httpUrl, onboardingId);
      expect(gatedOnboarding.phase).toBe("onboarding");
      expect(gatedOnboarding.status).toBe("in_progress");
      expect(gatedOnboarding.pendingApproval?.kind).toBe("approve_onboarding");
      expect(gatedOnboarding.specSummary).toContain(".agents/scripts.json");

      const confirmed = await postMissionAction(
        runtime.httpUrl,
        onboardingId,
        "mark-done"
      );
      expect(confirmed.status).toBe(200);
      const doneRow = await readMission(runtime.httpUrl, onboardingId);
      expect(doneRow.phase).toBe("done");
      expect(doneRow.status).toBe("done");
      expect(doneRow.pendingApproval).toBeNull();
      expect(doneRow.worktreePath).toBeNull();
      expect(doneRow.specSummary).toContain(".agents/scripts.json");

      // Archiving an onboarding Mission must never `git worktree remove` the
      // project root checkout.
      fs.writeFileSync(path.join(root, "kept.txt"), "root checkout\n");
      const archived = await postMissionAction(
        runtime.httpUrl,
        onboardingId,
        "archive"
      );
      expect(archived.status).toBe(200);
      expect((await readMission(runtime.httpUrl, onboardingId)).status).toBe(
        "archived"
      );
      expect(fs.existsSync(path.join(root, "kept.txt"))).toBe(true);
      expect(fs.readFileSync(path.join(root, "kept.txt"), "utf-8")).toBe(
        "root checkout\n"
      );
      expect(fs.existsSync(path.join(root, "README.md"))).toBe(true);
    } finally {
      ws.close();
      await runtime.stop();
      fs.rmSync(dir, { recursive: true, force: true });
    }
  }, 20_000);
});

describe("Onboarding Mission guards", () => {
  it('rejects transition_mission({ to: "done" }) outside onboarding and unknown transitions', async () => {
    const dir = makeTempDir("sakti-onboarding-guard-");
    const runtime = await startTestRuntime(dir);
    try {
      const root = makeProjectRepo(dir);
      const project = await registerProject(runtime.httpUrl, root);
      const planId = `${project.id}:plan`;

      await mcpCall(runtime.httpUrl, planId, "create_mission", {
        goal: "Ship the guard rails",
        name: "Guard Rails",
      });
      const mission = await approveMissionProposal(runtime.httpUrl, planId);
      expect(mission.phase).toBe("specify");

      const unknownTarget = await mcpCall(
        runtime.httpUrl,
        mission.id,
        "transition_mission",
        {
          to: "ship",
        }
      );
      expect(unknownTarget.isError).toBe(true);
      expect(unknownTarget.text).toContain(
        'requires to: "build" | "verify" | "done"'
      );

      // `done` is onboarding-only: `specify` must stay untouched.
      const specifyDone = await mcpCall(
        runtime.httpUrl,
        mission.id,
        "transition_mission",
        {
          summary: "premature",
          to: "done",
        }
      );
      expect(specifyDone.isError).toBe(true);
      expect(specifyDone.text).toContain("only valid for onboarding Missions");
      const stillSpecifying = await readMission(runtime.httpUrl, mission.id);
      expect(stillSpecifying.phase).toBe("specify");
      expect(stillSpecifying.status).toBe("todo");
      expect(stillSpecifying.specSummary).toBeNull();

      await mcpCall(runtime.httpUrl, mission.id, "transition_mission", {
        specSummary: "Do the guarded thing.\nmock_review:pass",
        to: "build",
      });
      expect(
        (await postMissionAction(runtime.httpUrl, mission.id, "approve-build"))
          .status
      ).toBe(200);
      const buildDone = await mcpCall(
        runtime.httpUrl,
        mission.id,
        "transition_mission",
        {
          summary: "premature",
          to: "done",
        }
      );
      expect(buildDone.isError).toBe(true);
      expect(buildDone.text).toContain("only valid for onboarding Missions");
      const stillBuilding = await readMission(runtime.httpUrl, mission.id);
      expect(stillBuilding.phase).toBe("build");
      expect(stillBuilding.status).toBe("in_progress");
    } finally {
      await runtime.stop();
      fs.rmSync(dir, { recursive: true, force: true });
    }
  }, 20_000);
});

describe("Plan progress digests", () => {
  it("injects completed Mission reports into Plan's outbound prompt only, keeps stored turns clean, and delivers them once", async () => {
    const dir = makeTempDir("sakti-plan-progress-");
    const runtime = await startTestRuntime(dir);
    const ws = await openWs(
      `${runtime.httpUrl.replace("http", "ws")}/ws?token=test-token`
    );
    const collector = collectEvents(ws);
    try {
      const root = makeProjectRepo(dir);
      const project = await registerProject(runtime.httpUrl, root);
      const planId = `${project.id}:plan`;

      // 1. A Mission that merges: its digest carries the branch diffstat.
      const mergedId = `${project.id}:progress-merge`;
      const mergedSpecifyEnd = collector.next(
        (event) => event.type === "turn.end" && event.workspaceId === mergedId,
        "progress merge specify turn.end"
      );
      await mcpCall(runtime.httpUrl, planId, "create_mission", {
        goal: "Ship the merged change",
        name: "Progress Merge",
      });
      expect((await approveMissionProposal(runtime.httpUrl, planId)).id).toBe(
        mergedId
      );
      await mergedSpecifyEnd;

      const mergedBuildEnd = collector.next(
        (event) => event.type === "turn.end" && event.workspaceId === mergedId,
        "progress merge build turn.end"
      );
      await mcpCall(runtime.httpUrl, mergedId, "transition_mission", {
        specSummary: "Add progress.ts.\nmock_review:pass",
        to: "build",
      });
      expect(
        (await postMissionAction(runtime.httpUrl, mergedId, "approve-build"))
          .status
      ).toBe(200);
      await mergedBuildEnd;

      const mergedWorktree =
        (await readMission(runtime.httpUrl, mergedId)).worktreePath ?? "";
      fs.writeFileSync(
        path.join(mergedWorktree, "progress.ts"),
        "export const progress = true;\n"
      );
      git(mergedWorktree, ["add", "."]);
      git(mergedWorktree, ["commit", "-q", "-m", "add progress"]);

      const mergedReviewEnd = collector.next(
        (event) => event.type === "turn.end" && event.workspaceId === mergedId,
        "progress merge review turn.end"
      );
      await mcpCall(runtime.httpUrl, mergedId, "transition_mission", {
        to: "verify",
      });
      await mergedReviewEnd;
      expect(
        (
          await waitForMission(
            runtime.httpUrl,
            mergedId,
            (mission) => mission.status === "in_review",
            "progress merge in review"
          )
        ).phase
      ).toBe("verify");
      expect(
        (await postMissionAction(runtime.httpUrl, mergedId, "complete-merge"))
          .status
      ).toBe(200);
      expect((await readMission(runtime.httpUrl, mergedId)).status).toBe(
        "done"
      );

      // 2. A Mission marked done without merging.
      const doneId = `${project.id}:progress-done`;
      const doneSpecifyEnd = collector.next(
        (event) => event.type === "turn.end" && event.workspaceId === doneId,
        "progress done specify turn.end"
      );
      await mcpCall(runtime.httpUrl, planId, "create_mission", {
        goal: "Ship via an external PR",
        name: "Progress Done",
      });
      expect((await approveMissionProposal(runtime.httpUrl, planId)).id).toBe(
        doneId
      );
      await doneSpecifyEnd;
      expect(
        (await postMissionAction(runtime.httpUrl, doneId, "mark-done")).status
      ).toBe(200);

      // 3. An onboarding Mission completed with `transition_mission({ to: "done" })`.
      const onboardingId = `${project.id}:project-onboarding`;
      const onboardingTurnEnd = collector.next(
        (event) =>
          event.type === "turn.end" && event.workspaceId === onboardingId,
        "onboarding turn.end"
      );
      expect(
        (await postMissionAction(runtime.httpUrl, planId, "start-onboarding"))
          .status
      ).toBe(200);
      await onboardingTurnEnd;
      const onboardingDone = await mcpCall(
        runtime.httpUrl,
        onboardingId,
        "transition_mission",
        {
          summary:
            "Wrote `AGENTS.md` and `.agents/scripts.json` for the project.",
          to: "done",
        }
      );
      expect(onboardingDone.isError).toBe(false);
      expect(
        (await postMissionAction(runtime.httpUrl, onboardingId, "mark-done"))
          .status
      ).toBe(200);

      // All three completions are queued and still invisible to Plan's UI.
      const queued = await Effect.runPromise(
        runtime.historyStore.listUndeliveredPlanProgressUpdates(project.id)
      );
      expect(queued).toHaveLength(3);
      expect(queued.map((digest) => digest.outcome)).toStrictEqual([
        "merged",
        "done",
        "done",
      ]);

      // The next Plan prompt carries them as a `<system_progress_update>` prefix.
      collector.events.length = 0;
      const planTurn1End = waitForTurnEnd(collector, planId);
      ws.send(
        JSON.stringify({
          text: "what landed while I was away?",
          type: "chat.send",
          workspaceId: planId,
        })
      );
      await planTurn1End;
      const planTurn1 = (await readTurns(runtime.httpUrl, planId)).at(-1);
      // Stored turn text stays exactly what the user typed.
      expect(planTurn1?.userText).toBe("what landed while I was away?");
      const outbound1 =
        planTurn1?.blocks
          .map((block) =>
            block.payload.kind === "text" ? block.payload.text : ""
          )
          .join("\n") ?? "";
      expect(outbound1).toContain("<system_progress_update");
      expect(outbound1).toContain("</system_progress_update>");
      expect(outbound1).toContain("NOT a user request");
      expect(outbound1).toContain('outcome="merged"');
      expect(outbound1).toContain("Progress Merge");
      expect(outbound1).toContain("Progress Done");
      expect(outbound1).toContain('workflow="onboarding"');
      expect(outbound1).toContain("Project Onboarding");
      expect(outbound1).toContain("DiffStat:");
      expect(outbound1).toContain("progress.ts");
      expect(outbound1).toContain(
        "Current user message:\nwhat landed while I was away?"
      );

      // Delivered: nothing left for the next Plan prompt.
      expect(
        await Effect.runPromise(
          runtime.historyStore.listUndeliveredPlanProgressUpdates(project.id)
        )
      ).toHaveLength(0);
      const planTurn2End = waitForTurnEnd(collector, planId);
      ws.send(
        JSON.stringify({
          text: "and now?",
          type: "chat.send",
          workspaceId: planId,
        })
      );
      await planTurn2End;
      const planTurn2 = (await readTurns(runtime.httpUrl, planId)).at(-1);
      expect(planTurn2?.userText).toBe("and now?");
      const outbound2 =
        planTurn2?.blocks
          .map((block) =>
            block.payload.kind === "text" ? block.payload.text : ""
          )
          .join("\n") ?? "";
      expect(outbound2).not.toContain("system_progress_update");
      expect(outbound2).toContain("Echo: and now?");
    } finally {
      ws.close();
      await runtime.stop();
      fs.rmSync(dir, { recursive: true, force: true });
    }
  }, 30_000);

  it("auto-dismisses open gates on user prompt and allows dismiss-mission on Missions", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-auto-dismiss-"));
    const runtime = await startTestRuntime(dir);
    const ws = await openWs(
      `${runtime.httpUrl.replace("http", "ws")}/ws?token=test-token`
    );
    const collector = collectEvents(ws);
    try {
      const root = makeProjectRepo(dir);
      const project = await registerProject(runtime.httpUrl, root);
      const planId = `${project.id}:plan`;

      // Stage a Mission proposal on Plan.
      await mcpCall(runtime.httpUrl, planId, "create_mission", {
        goal: "Test auto-dismiss on user prompt",
        name: "Auto Dismiss",
        slug: "auto-dismiss",
      });
      const stagedPlan = await readMission(runtime.httpUrl, planId);
      expect(stagedPlan.pendingApproval?.kind).toBe("approve_mission");

      // Sending a user prompt automatically dismisses the open gate.
      const turnEnd = collector.next(
        (event) => event.type === "turn.end" && event.workspaceId === planId,
        "plan auto-dismiss turn.end"
      );
      ws.send(
        JSON.stringify({
          text: "Actually, change the scope first",
          type: "chat.send",
          workspaceId: planId,
        })
      );
      await turnEnd;

      const updatedPlan = await readMission(runtime.httpUrl, planId);
      expect(updatedPlan.pendingApproval).toBeNull();
      const planTurns = await readTurns(runtime.httpUrl, planId);
      const userTurn = planTurns.at(-1);
      expect(userTurn?.userText).toBe("Actually, change the scope first");
      const echoedPrompt =
        userTurn?.blocks
          .map((block) =>
            block.payload.kind === "text" ? block.payload.text : ""
          )
          .join("\n") ?? "";
      expect(echoedPrompt).toContain("Mission Approval Gate");
      expect(echoedPrompt).toContain("currently dismissed");
      expect(echoedPrompt).toContain("create_mission");
      expect(
        planTurns.some((turn) =>
          turn.blocks.some(
            (block) =>
              block.payload.kind === "notice" &&
              block.payload.label === "Mission Dismissed"
          )
        )
      ).toBe(true);

      // Start onboarding, stage approve_onboarding, and dismiss via HTTP.
      const onboardingId = `${project.id}:project-onboarding`;
      const onboardingTurnEnd = collector.next(
        (event) =>
          event.type === "turn.end" && event.workspaceId === onboardingId,
        "onboarding initial turn.end"
      );
      const onboardingRes = await postMissionAction(
        runtime.httpUrl,
        planId,
        "start-onboarding"
      );
      expect(onboardingRes.status).toBe(200);
      await onboardingTurnEnd;
      await mcpCall(runtime.httpUrl, onboardingId, "transition_mission", {
        summary: "Draft summary",
        to: "done",
      });
      const stagedOnboarding = await readMission(runtime.httpUrl, onboardingId);
      expect(stagedOnboarding.pendingApproval?.kind).toBe("approve_onboarding");

      const dismissed = await postMissionAction(
        runtime.httpUrl,
        onboardingId,
        "dismiss-mission"
      );
      expect(dismissed.status).toBe(200);
      const afterDismiss = await readMission(runtime.httpUrl, onboardingId);
      expect(afterDismiss.pendingApproval).toBeNull();
      const onboardingTurns = await readTurns(runtime.httpUrl, onboardingId);
      expect(
        onboardingTurns.some((turn) =>
          turn.blocks.some(
            (block) =>
              block.payload.kind === "notice" &&
              block.payload.label === "Onboarding Dismissed"
          )
        )
      ).toBe(true);
    } finally {
      ws.close();
      await runtime.stop();
      fs.rmSync(dir, { recursive: true, force: true });
    }
  }, 30_000);
});
