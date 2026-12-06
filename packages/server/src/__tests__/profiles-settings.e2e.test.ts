import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import { Effect, Exit, Scope } from "effect";
import { describe, expect, it } from "vite-plus/test";

import type {
  ConfigOptionDto,
  HarnessAvailabilityDto,
  ProfileDto,
  ProfileRoles,
  ProjectWithWorkspacesDto,
  ServerEvent,
  SettingsProfilesDto,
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

/** Temp project repo: one commit so Mission worktrees can be allocated. */
const makeProjectRepo = (dir: string): string => {
  const root = path.join(dir, "repo");
  fs.mkdirSync(root);
  git(root, ["init", "-q", "-b", "main"]);
  git(root, ["config", "user.email", "test@example.com"]);
  git(root, ["config", "user.name", "Test"]);
  fs.writeFileSync(path.join(root, "README.md"), "root\n");
  git(root, ["add", "."]);
  git(root, ["commit", "-q", "-m", "init"]);
  return root;
};

interface TestRuntime {
  readonly httpUrl: string;
  readonly historyStore: RuntimeHandle["historyStore"];
  readonly stop: () => Promise<void>;
}

const startTestRuntime = async (
  dir: string,
  label = "history"
): Promise<TestRuntime> => {
  const scope = Effect.runSync(Scope.make());
  const runtime = await Effect.runPromise(
    startRuntime({
      dbPath: path.join(dir, `${label}.sqlite3`),
      harnessScriptPath: HARNESS_SCRIPT_PATH,
      token: "test-token",
    }).pipe(Scope.provide(scope))
  );
  return {
    historyStore: runtime.historyStore,
    httpUrl: runtime.httpUrl,
    stop: () => Effect.runPromise(Scope.close(scope, Exit.void)),
  };
};

const waitFor = async (
  condition: () => boolean,
  label: string,
  timeoutMs = 10_000
): Promise<void> => {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (condition()) {
      return;
    }
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
  throw new Error(`timed out waiting for ${label}`);
};

const openWs = async (httpUrl: string): Promise<WebSocket> => {
  const ws = new WebSocket(
    `${httpUrl.replace("http", "ws")}/ws?token=test-token`
  );
  await new Promise<void>((resolve, reject) => {
    ws.addEventListener("open", () => resolve(), { once: true });
    ws.addEventListener("error", () => reject(new Error("ws open failed")), {
      once: true,
    });
  });
  return ws;
};

interface EventCollector {
  readonly events: ServerEvent[];
  readonly next: (
    predicate: (event: ServerEvent) => boolean,
    label: string,
    timeoutMs?: number
  ) => Promise<ServerEvent>;
}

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

const jsonRequest = async <T>(
  httpUrl: string,
  route: string,
  init?: RequestInit
): Promise<{ status: number; body: T | null }> => {
  const response = await fetch(`${httpUrl}${route}`, {
    ...init,
    headers: { ...AUTH, ...init?.headers },
  });
  const text = await response.text();
  return {
    body: text.length === 0 ? null : (JSON.parse(text) as T),
    status: response.status,
  };
};

const readProfiles = async (httpUrl: string): Promise<SettingsProfilesDto> => {
  const { body } = await jsonRequest<SettingsProfilesDto>(
    httpUrl,
    "/settings/profiles"
  );
  if (body === null) {
    throw new Error("no profiles body");
  }
  return body;
};

const createProfile = async (
  httpUrl: string,
  input: { name: string; roles: ProfileRoles }
): Promise<ProfileDto> => {
  const { body, status } = await jsonRequest<{ profile: ProfileDto }>(
    httpUrl,
    "/settings/profiles",
    {
      body: JSON.stringify(input),
      headers: { "content-type": "application/json" },
      method: "POST",
    }
  );
  if (status !== 201 || body === null) {
    throw new Error(`create profile failed: ${status}`);
  }
  return body.profile;
};

const activateProfile = async (
  httpUrl: string,
  profileId: string
): Promise<SettingsProfilesDto> => {
  const { body } = await jsonRequest<SettingsProfilesDto>(
    httpUrl,
    "/settings/active-profile",
    {
      body: JSON.stringify({ profileId }),
      headers: { "content-type": "application/json" },
      method: "POST",
    }
  );
  if (body === null) {
    throw new Error("no active-profile body");
  }
  return body;
};

const readHarnesses = async (
  httpUrl: string
): Promise<readonly HarnessAvailabilityDto[]> => {
  const { body } = await jsonRequest<{ harnesses: HarnessAvailabilityDto[] }>(
    httpUrl,
    "/harnesses"
  );
  return body?.harnesses ?? [];
};

const discoverHarness = async (
  httpUrl: string,
  harnessId: string
): Promise<readonly ConfigOptionDto[]> => {
  const { body } = await jsonRequest<{ configOptions: ConfigOptionDto[] }>(
    httpUrl,
    `/harnesses/${harnessId}/discover`,
    { method: "POST" }
  );
  return body?.configOptions ?? [];
};

const setHarnessBinaryPath = async (
  httpUrl: string,
  harnessId: string,
  binaryPath: string | null
): Promise<readonly HarnessAvailabilityDto[]> => {
  const { body } = await jsonRequest<{ harnesses: HarnessAvailabilityDto[] }>(
    httpUrl,
    `/harnesses/${harnessId}/binary-path`,
    {
      body: JSON.stringify({ binaryPath }),
      headers: { "content-type": "application/json" },
      method: "PUT",
    }
  );
  return body?.harnesses ?? [];
};

const registerProject = async (
  httpUrl: string,
  rootPath: string
): Promise<ProjectWithWorkspacesDto> => {
  const { body } = await jsonRequest<{ project: ProjectWithWorkspacesDto }>(
    httpUrl,
    "/projects",
    {
      body: JSON.stringify({ rootPath }),
      headers: { "content-type": "application/json" },
      method: "POST",
    }
  );
  if (body === null) {
    throw new Error("no project body");
  }
  return body.project;
};

const readProject = async (
  httpUrl: string,
  projectId: string
): Promise<ProjectWithWorkspacesDto> => {
  const { body } = await jsonRequest<{
    projects: ProjectWithWorkspacesDto[];
  }>(httpUrl, "/projects");
  const project = body?.projects.find((entry) => entry.id === projectId);
  if (project === undefined) {
    throw new Error(`project ${projectId} not found`);
  }
  return project;
};

const postMissionAction = async (
  httpUrl: string,
  workspaceId: string,
  route: string
): Promise<{ status: number; body: unknown }> => {
  const { body, status } = await jsonRequest<unknown>(
    httpUrl,
    `/workspaces/${encodeURIComponent(workspaceId)}/${route}`,
    { method: "POST" }
  );
  return { body, status };
};

const readWorkspaceRow = async (
  httpUrl: string,
  workspaceId: string
): Promise<WorkspaceRowDto> => {
  const { body } = await jsonRequest<{ mission: WorkspaceRowDto }>(
    httpUrl,
    `/workspaces/${encodeURIComponent(workspaceId)}/mission`
  );
  if (body === null) {
    throw new Error(`no workspace row for ${workspaceId}`);
  }
  return body.mission;
};

const readTurns = async (
  httpUrl: string,
  workspaceId: string
): Promise<readonly TurnSummaryDto[]> => {
  const { body } = await jsonRequest<{ turns: TurnSummaryDto[] }>(
    httpUrl,
    `/workspaces/${encodeURIComponent(workspaceId)}/turns`
  );
  return body?.turns ?? [];
};

const waitForLatestTurnSettled = async (
  httpUrl: string,
  workspaceId: string,
  label: string,
  timeoutMs = 10_000
): Promise<TurnSummaryDto> => {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const latest = (await readTurns(httpUrl, workspaceId)).at(-1);
    if (latest !== undefined && latest.status !== "streaming") {
      return latest;
    }
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
  throw new Error(`timed out waiting for ${label}`);
};

const waitForMission = async (
  httpUrl: string,
  workspaceId: string,
  predicate: (mission: WorkspaceRowDto) => boolean,
  label: string,
  timeoutMs = 10_000
): Promise<WorkspaceRowDto> => {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const mission = await readWorkspaceRow(httpUrl, workspaceId);
    if (predicate(mission)) {
      return mission;
    }
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
  throw new Error(`timed out waiting for ${label}`);
};

interface McpFrame {
  readonly result?: {
    readonly content?: readonly { text: string; type: string }[];
    readonly isError?: boolean;
  };
}

const mcpCall = async (
  httpUrl: string,
  workspaceId: string,
  name: string,
  args: Record<string, unknown>
): Promise<{ isError: boolean; text: string }> => {
  const response = await fetch(`${httpUrl}/mcp`, {
    body: JSON.stringify({
      id: 3,
      jsonrpc: "2.0",
      method: "tools/call",
      params: { arguments: args, name },
    }),
    headers: {
      "content-type": "application/json",
      "x-sakti-token": "test-token",
      "x-sakti-workspace-id": workspaceId,
    },
    method: "POST",
  });
  const text = await response.text();
  const frame = text.length === 0 ? null : (JSON.parse(text) as McpFrame);
  return {
    isError: frame?.result?.isError === true,
    text: (frame?.result?.content ?? []).map((part) => part.text).join("\n"),
  };
};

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

const seedPlanWorkspace = async (
  runtime: TestRuntime,
  workspaceId: string
): Promise<void> => {
  await Effect.runPromise(
    runtime.historyStore.seedWorkspace({
      projectId: `project-${workspaceId}`,
      projectName: "Sakti Code",
      projectRootPath: "/tmp/sakti",
      workspaceId,
      workspaceKind: "plan",
      workspaceName: "Plan",
    })
  );
};

const profileRoles = (input: {
  readonly plan: string;
  readonly specify: string | null;
  readonly build: string;
  readonly review: string;
  readonly buildModel?: string | null;
  readonly buildThinking?: string | null;
}): ProfileRoles => ({
  build: {
    harnessId: input.build,
    modelId: input.buildModel ?? null,
    thinkingLevel: input.buildThinking ?? null,
  },
  plan: { harnessId: input.plan, modelId: null, thinkingLevel: null },
  review: { harnessId: input.review, modelId: null, thinkingLevel: null },
  specify:
    input.specify === null
      ? null
      : { harnessId: input.specify, modelId: null, thinkingLevel: null },
});

const configs = (
  collector: EventCollector
): Extract<ServerEvent, { type: "workspace.config" }>[] =>
  collector.events.filter(
    (event): event is Extract<ServerEvent, { type: "workspace.config" }> =>
      event.type === "workspace.config"
  );

describe("Profiles CRUD over HTTP", () => {
  it("seeds Balanced/Deep/Fast with real harness ids and persists create, update, activate, and delete", async () => {
    const dir = makeTempDir("sakti-profiles-crud-");
    const runtime = await startTestRuntime(dir, "profiles");
    try {
      const initial = await readProfiles(runtime.httpUrl);
      expect(initial.activeProfileId).toBe("balanced");
      expect(initial.profiles.map((profile) => profile.id)).toStrictEqual([
        "balanced",
        "deep",
        "fast",
      ]);
      expect(
        initial.profiles.every((profile) => profile.isBuiltin)
      ).toBeTruthy();

      // Seeds reference real harness ids and `null` model/thinking, never a
      // fake display label; an unset `specify` inherits `plan`.
      const [balanced, deep] = initial.profiles;
      expect(balanced?.roles.plan).toStrictEqual({
        harnessId: "vibe-acp",
        modelId: null,
        thinkingLevel: null,
      });
      expect(balanced?.roles.specify).toBeNull();
      expect(deep?.roles.review.harnessId).toBe("antigravity");

      const created = await createProfile(runtime.httpUrl, {
        name: "Ship It",
        roles: profileRoles({
          build: "vibe-acp",
          plan: "vibe-acp",
          review: "antigravity",
          specify: null,
        }),
      });
      expect(created.id).toBe("ship-it");
      expect(created.isBuiltin).toBe(false);
      expect(created.roles.review).toStrictEqual({
        harnessId: "antigravity",
        modelId: null,
        thinkingLevel: null,
      });

      // Update renames and rewrites the role matrix.
      const updated = await jsonRequest<{ profile: ProfileDto }>(
        runtime.httpUrl,
        `/settings/profiles/${created.id}`,
        {
          body: JSON.stringify({
            name: "Ship Faster",
            roles: profileRoles({
              build: "antigravity",
              buildModel: "mistral-small",
              buildThinking: "high",
              plan: "antigravity",
              review: "antigravity",
              specify: "vibe-acp",
            }),
          }),
          headers: { "content-type": "application/json" },
          method: "PUT",
        }
      );
      expect(updated.status).toBe(200);
      expect(updated.body?.profile.name).toBe("Ship Faster");
      expect(updated.body?.profile.roles.build).toStrictEqual({
        harnessId: "antigravity",
        modelId: "mistral-small",
        thinkingLevel: "high",
      });
      expect(updated.body?.profile.roles.specify?.harnessId).toBe("vibe-acp");

      // Activate, then delete: the active pointer falls back to a built-in.
      const activated = await activateProfile(runtime.httpUrl, created.id);
      expect(activated.activeProfileId).toBe("ship-it");
      const persisted = await Effect.runPromise(
        runtime.historyStore.getActiveProfile()
      );
      expect(persisted?.id).toBe("ship-it");

      const deleted = await jsonRequest(
        runtime.httpUrl,
        `/settings/profiles/${created.id}`,
        { method: "DELETE" }
      );
      expect(deleted.status).toBe(204);
      const after = await readProfiles(runtime.httpUrl);
      expect(after.profiles.map((profile) => profile.id)).toStrictEqual([
        "balanced",
        "deep",
        "fast",
      ]);
      expect(after.activeProfileId).toBe("balanced");

      const unknown = await jsonRequest(
        runtime.httpUrl,
        "/settings/profiles/nope",
        { method: "DELETE" }
      );
      expect(unknown.status).toBe(404);
      const badActivation = await jsonRequest<unknown>(
        runtime.httpUrl,
        "/settings/active-profile",
        {
          body: JSON.stringify({ profileId: "nope" }),
          headers: { "content-type": "application/json" },
          method: "POST",
        }
      );
      expect(badActivation.status).toBe(404);
    } finally {
      await runtime.stop();
      fs.rmSync(dir, { force: true, recursive: true });
    }
  });
});

describe("Harness model catalogs", () => {
  it("caches a live catalog from Refresh Models and from any session that opens", async () => {
    const dir = makeTempDir("sakti-harness-discover-");
    const runtime = await startTestRuntime(dir, "discover");
    try {
      const before = await readHarnesses(runtime.httpUrl);
      expect(before.map((entry) => entry.id)).toStrictEqual([
        "vibe-acp",
        "antigravity",
      ]);
      expect(before[0]?.configOptions).toStrictEqual([]);
      expect(before[0]?.binaryPathOverride).toBeNull();

      // Refresh Models: initialize + ephemeral session/new in a scratch dir.
      const discovered = await discoverHarness(runtime.httpUrl, "vibe-acp");
      expect(discovered.map((option) => option.id)).toStrictEqual([
        "model",
        "thinking",
        "mode",
      ]);
      expect(
        discovered
          .find((option) => option.id === "model")
          ?.options.map((choice) => choice.value)
      ).toStrictEqual(["mistral-large", "mistral-small"]);

      const cached = await readHarnesses(runtime.httpUrl);
      expect(
        cached
          .find((entry) => entry.id === "vibe-acp")
          ?.configOptions.map((option) => option.id)
      ).toStrictEqual(["model", "thinking", "mode"]);
      // The other harness keeps its empty placeholder catalog.
      expect(
        cached.find((entry) => entry.id === "antigravity")?.configOptions
      ).toStrictEqual([]);

      // Binary path overrides persist and re-resolve cleanly.
      const overridden = await setHarnessBinaryPath(
        runtime.httpUrl,
        "vibe-acp",
        HARNESS_SCRIPT_PATH
      );
      expect(
        overridden.find((entry) => entry.id === "vibe-acp")?.binaryPathOverride
      ).toBe(HARNESS_SCRIPT_PATH);
      const cleared = await setHarnessBinaryPath(
        runtime.httpUrl,
        "vibe-acp",
        null
      );
      expect(
        cleared.find((entry) => entry.id === "vibe-acp")?.binaryPathOverride
      ).toBeNull();
    } finally {
      await runtime.stop();
      fs.rmSync(dir, { force: true, recursive: true });
    }
  });

  it("passively caches configOptions whenever a session opens", async () => {
    const dir = makeTempDir("sakti-harness-passive-");
    const runtime = await startTestRuntime(dir, "passive");
    const workspaceId = "ws-passive";
    await seedPlanWorkspace(runtime, workspaceId);
    const ws = await openWs(runtime.httpUrl);
    const collector = collectEvents(ws);
    try {
      expect(
        (await readHarnesses(runtime.httpUrl))[0]?.configOptions
      ).toStrictEqual([]);
      const ended = collector.next(
        (event) => event.type === "turn.end",
        "first turn"
      );
      ws.send(
        JSON.stringify({ text: "hello", type: "chat.send", workspaceId })
      );
      await ended;

      const catalog = (await readHarnesses(runtime.httpUrl)).find(
        (entry) => entry.id === "vibe-acp"
      )?.configOptions;
      expect(catalog?.map((option) => option.id)).toStrictEqual([
        "model",
        "thinking",
        "mode",
      ]);
    } finally {
      ws.close();
      await runtime.stop();
      fs.rmSync(dir, { force: true, recursive: true });
    }
  });
});

describe("Workspace precedence vs the active Profile", () => {
  it("pins on a manual composer edit and restores the role config through workspace.resetToProfile", async () => {
    const dir = makeTempDir("sakti-profile-override-");
    const runtime = await startTestRuntime(dir, "override");
    const workspaceId = "ws-override";
    await seedPlanWorkspace(runtime, workspaceId);
    const ws = await openWs(runtime.httpUrl);
    const collector = collectEvents(ws);
    try {
      // "Fast" plans on Antigravity: the reset target is observable.
      await activateProfile(runtime.httpUrl, "fast");

      ws.send(
        JSON.stringify({
          configId: "model",
          type: "workspace.setConfig",
          value: "mistral-small",
          workspaceId,
        })
      );
      await waitFor(
        () =>
          configs(collector).some(
            (event) => event.selected.modelId === "mistral-small"
          ),
        "model override replay"
      );
      expect(
        configs(collector).find(
          (event) => event.selected.modelId === "mistral-small"
        )?.overridesProfile
      ).toBe(true);
      expect(
        (await readWorkspaceRow(runtime.httpUrl, workspaceId)).overridesProfile
      ).toBe(true);

      // Back to the Profile default: Fast's `plan` role is Antigravity.
      ws.send(
        JSON.stringify({ type: "workspace.resetToProfile", workspaceId })
      );
      await waitFor(
        () =>
          configs(collector).some(
            (event) =>
              event.overridesProfile === false &&
              event.harnessId === "antigravity"
          ),
        "reset to profile default"
      );
      const session = await Effect.runPromise(
        runtime.historyStore.getWorkspaceSession(workspaceId)
      );
      expect(session?.harnessId).toBe("antigravity");
      expect(session?.harnessSessionId).toBeNull();
      expect(
        (await readWorkspaceRow(runtime.httpUrl, workspaceId)).overridesProfile
      ).toBe(false);
      const prefs = await Effect.runPromise(
        runtime.historyStore.getWorkspaceConfig(workspaceId)
      );
      expect(prefs?.modelId).toBeNull();
      expect(prefs?.thinkingLevel).toBeNull();
    } finally {
      ws.close();
      await runtime.stop();
      fs.rmSync(dir, { force: true, recursive: true });
    }
  });

  it("gives new Plan workspaces and Missions the active Profile roles, and pins create_mission({ harnessId })", async () => {
    const dir = makeTempDir("sakti-profile-missions-");
    const runtime = await startTestRuntime(dir, "mission-roles");
    try {
      const profile = await createProfile(runtime.httpUrl, {
        name: "Antigravity Specs",
        roles: profileRoles({
          build: "vibe-acp",
          plan: "antigravity",
          review: "vibe-acp",
          specify: "antigravity",
        }),
      });
      await activateProfile(runtime.httpUrl, profile.id);

      const root = makeProjectRepo(dir);
      const project = await registerProject(runtime.httpUrl, root);
      const planId = `${project.id}:plan`;

      // New Plan workspace inherits the active Profile's `plan` role.
      const planSession = await Effect.runPromise(
        runtime.historyStore.getWorkspaceSession(planId)
      );
      expect(planSession?.harnessId).toBe("antigravity");

      // Mission without `harnessId` follows the `specify` role.
      const createdMission = await mcpCall(
        runtime.httpUrl,
        planId,
        "create_mission",
        {
          goal: "Spec on Antigravity",
          name: "Spec Mission",
        }
      );
      expect(createdMission.isError, createdMission.text).toBe(false);
      const specified = findMission(
        await readProject(runtime.httpUrl, project.id),
        "Spec Mission"
      );
      expect(specified.overridesProfile).toBe(false);
      expect(
        (
          await Effect.runPromise(
            runtime.historyStore.getWorkspaceSession(specified.id)
          )
        )?.harnessId
      ).toBe("antigravity");
      await waitForLatestTurnSettled(
        runtime.httpUrl,
        specified.id,
        "specify turn"
      );

      // An explicit harness pins the Mission (`overridesProfile`).
      await mcpCall(runtime.httpUrl, planId, "create_mission", {
        goal: "Pin to Vibe",
        harnessId: "vibe-acp",
        name: "Pinned Mission",
      });
      const pinned = findMission(
        await readProject(runtime.httpUrl, project.id),
        "Pinned Mission"
      );
      expect(pinned.overridesProfile).toBe(true);
      expect(
        (
          await Effect.runPromise(
            runtime.historyStore.getWorkspaceSession(pinned.id)
          )
        )?.harnessId
      ).toBe("vibe-acp");
      await waitForLatestTurnSettled(
        runtime.httpUrl,
        pinned.id,
        "pinned specify turn"
      );
    } finally {
      await runtime.stop();
      fs.rmSync(dir, { force: true, recursive: true });
    }
  });
});

/** Text of every text block of one workspace's turns, oldest first. */
const turnText = (turns: readonly TurnSummaryDto[]): string =>
  turns
    .flatMap((turn) =>
      turn.blocks.map((block) =>
        block.payload.kind === "text" ? block.payload.text : ""
      )
    )
    .join("\n");

/** Registers a git project and opens its `specify` Mission on the mock ACP. */
const openMission = async (
  runtime: TestRuntime,
  dir: string,
  name: string,
  goal: string
): Promise<{ missionId: string; projectId: string; planId: string }> => {
  const root = makeProjectRepo(dir);
  const project = await registerProject(runtime.httpUrl, root);
  const planId = `${project.id}:plan`;
  const created = await mcpCall(runtime.httpUrl, planId, "create_mission", {
    goal,
    name,
  });
  expect(created.isError, created.text).toBe(false);
  const mission = findMission(
    await readProject(runtime.httpUrl, project.id),
    name
  );
  await waitForLatestTurnSettled(runtime.httpUrl, mission.id, "specify turn");
  return { missionId: mission.id, planId, projectId: project.id };
};

const gateAndApprove = async (
  runtime: TestRuntime,
  missionId: string,
  specSummary: string
): Promise<number> => {
  const toBuild = await mcpCall(
    runtime.httpUrl,
    missionId,
    "transition_mission",
    { specSummary, to: "build" }
  );
  expect(toBuild.isError, toBuild.text).toBe(false);
  const approved = await postMissionAction(
    runtime.httpUrl,
    missionId,
    "approve-build"
  );
  return approved.status;
};

describe("Approve to Build role handoff", () => {
  it("applies the Profile build role live on the same harness via session/set_config_option", async () => {
    const dir = makeTempDir("sakti-build-live-");
    const runtime = await startTestRuntime(dir, "build-live");
    const ws = await openWs(runtime.httpUrl);
    const collector = collectEvents(ws);
    try {
      const profile = await createProfile(runtime.httpUrl, {
        name: "Build Swing",
        roles: profileRoles({
          build: "vibe-acp",
          buildModel: "mistral-small",
          buildThinking: "high",
          plan: "vibe-acp",
          review: "vibe-acp",
          specify: "vibe-acp",
        }),
      });
      await activateProfile(runtime.httpUrl, profile.id);

      const { missionId } = await openMission(
        runtime,
        dir,
        "Live Build",
        "count-prompts live model switch"
      );

      // The build role's model lands through ACP, not a fresh subprocess:
      // the mock keeps `count-prompts` on the SAME process, so the build turn
      // reports prompt 2 instead of restarting at 1.
      const buildConfig = collector.next(
        (event) =>
          event.type === "workspace.config" &&
          event.workspaceId === missionId &&
          event.selected.modelId === "mistral-small",
        "build role model applied"
      );
      expect(
        await gateAndApprove(
          runtime,
          missionId,
          "Live model switch. count-prompts"
        )
      ).toBe(200);
      await buildConfig;

      const lastConfig = configs(collector)
        .filter((event) => event.workspaceId === missionId)
        .at(-1);
      expect(lastConfig?.harnessId).toBe("vibe-acp");
      expect(lastConfig?.selected.thinkingLevel).toBe("high");
      expect(lastConfig?.overridesProfile).toBe(false);

      const prefs = await Effect.runPromise(
        runtime.historyStore.getWorkspaceConfig(missionId)
      );
      expect(prefs?.modelId).toBe("mistral-small");
      expect(prefs?.thinkingLevel).toBe("high");
      expect(
        (
          await Effect.runPromise(
            runtime.historyStore.getWorkspaceSession(missionId)
          )
        )?.harnessId
      ).toBe("vibe-acp");

      const buildTurn = await waitForLatestTurnSettled(
        runtime.httpUrl,
        missionId,
        "build turn"
      );
      const text = turnText(await readTurns(runtime.httpUrl, missionId));
      expect(buildTurn.userText).toContain("Live model switch.");
      expect(text).toContain("count-2");
    } finally {
      ws.close();
      await runtime.stop();
      fs.rmSync(dir, { force: true, recursive: true });
    }
  });

  it("recycles onto the build harness and seeds the build session from the spec handoff", async () => {
    const dir = makeTempDir("sakti-build-handoff-");
    const runtime = await startTestRuntime(dir, "build-handoff");
    const ws = await openWs(runtime.httpUrl);
    const collector = collectEvents(ws);
    try {
      const profile = await createProfile(runtime.httpUrl, {
        name: "Cross Harness",
        roles: profileRoles({
          build: "antigravity",
          plan: "vibe-acp",
          review: "vibe-acp",
          specify: "vibe-acp",
        }),
      });
      await activateProfile(runtime.httpUrl, profile.id);

      const { missionId } = await openMission(
        runtime,
        dir,
        "Cross Handoff",
        "count-prompts cross-harness handoff"
      );
      expect(
        (
          await Effect.runPromise(
            runtime.historyStore.getWorkspaceSession(missionId)
          )
        )?.harnessId
      ).toBe("vibe-acp");

      expect(
        await gateAndApprove(
          runtime,
          missionId,
          "Cross harness handoff. count-prompts"
        )
      ).toBe(200);
      await waitFor(
        () =>
          configs(collector).some(
            (event) =>
              event.workspaceId === missionId &&
              event.harnessId === "antigravity"
          ),
        "build harness config"
      );

      const session = await Effect.runPromise(
        runtime.historyStore.getWorkspaceSession(missionId)
      );
      expect(session?.harnessId).toBe("antigravity");

      const buildTurn = await waitForLatestTurnSettled(
        runtime.httpUrl,
        missionId,
        "cross harness build turn"
      );
      expect(buildTurn.userText).toContain("Cross harness handoff.");
      // Fresh subprocess for the build role: the prompt counter restarts.
      expect(turnText(await readTurns(runtime.httpUrl, missionId))).toContain(
        "count-1"
      );
      expect(
        (await readWorkspaceRow(runtime.httpUrl, missionId)).overridesProfile
      ).toBe(false);
    } finally {
      ws.close();
      await runtime.stop();
      fs.rmSync(dir, { force: true, recursive: true });
    }
  });
});

describe("Adversarial Review role", () => {
  it("launches the review session on the Profile review role", async () => {
    const dir = makeTempDir("sakti-review-role-");
    const runtime = await startTestRuntime(dir, "review-role");
    try {
      const profile = await createProfile(runtime.httpUrl, {
        name: "Reviewer",
        roles: profileRoles({
          build: "vibe-acp",
          plan: "vibe-acp",
          review: "antigravity",
          specify: "vibe-acp",
        }),
      });
      await activateProfile(runtime.httpUrl, profile.id);

      const { missionId } = await openMission(
        runtime,
        dir,
        "Review Role",
        "review on antigravity"
      );
      expect(
        await gateAndApprove(runtime, missionId, "mock_review:pass Ship it.")
      ).toBe(200);
      await waitForLatestTurnSettled(runtime.httpUrl, missionId, "build turn");

      const toReview = await mcpCall(
        runtime.httpUrl,
        missionId,
        "transition_mission",
        { to: "review" }
      );
      expect(toReview.isError, toReview.text).toBe(false);

      await waitForMission(
        runtime.httpUrl,
        missionId,
        (mission) => mission.phase === "review",
        "review phase"
      );
      expect(
        (
          await Effect.runPromise(
            runtime.historyStore.getWorkspaceSession(missionId)
          )
        )?.harnessId
      ).toBe("antigravity");
      const reviewTurn = await waitForLatestTurnSettled(
        runtime.httpUrl,
        missionId,
        "review turn"
      );
      expect(reviewTurn.userText).toContain("Adversarial Review agent");
      // Fresh, zero-history session (recycled subprocess resets the counter).
      expect(turnText(await readTurns(runtime.httpUrl, missionId))).toContain(
        "SESSION_PROMPT_COUNT:1"
      );
    } finally {
      await runtime.stop();
      fs.rmSync(dir, { force: true, recursive: true });
    }
  });
});
