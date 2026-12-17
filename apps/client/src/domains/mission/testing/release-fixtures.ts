import catalog from "~/fixtures/protocol/agent/catalog.json";
import preferences from "~/fixtures/protocol/agent/preferences.json";
import base from "~/fixtures/protocol/mission/mission.json";
import exploration from "~/fixtures/protocol/exploration/completed.json";
import type { BuildPreparation, BuildPreparationError } from "~/contracts/build";
import type { ChatActivity } from "~/contracts/chat";
import type { MissionSpecification, MissionTurn } from "~/contracts/specify";
import type { PlanTurn } from "~/domains/captain/plan-api";
import type { Mission, Proposal } from "../wire";
import { hostOrigin } from "~/shared/host/host-connection";
import type { WorkSlice } from "../work-slices/work-slices";

const id = (n: number) => `00000000-1111-4111-8111-${String(n).padStart(12, "0")}`;
const repos = base.projects;
const leader = {
  profile_id: null,
  configuration: { agent_id: "mistral-vibe", model: "devstral-2", options: {} },
};
const missionSeeds = [
  {
    title: "Add audit events",
    request: "Record sign-in and role changes before release.",
    phase: "specify",
    reply:
      "I drafted the audit event schema. Please review the retention rules before we start Build.",
  },
  {
    title: "Fix the export crash",
    request: "Fix the crash when an export is cancelled.",
    phase: "build",
    reply: "API reproduced the crash. Desktop is waiting for the API cancellation fix.",
  },
  {
    title: "Update release status",
    request: "Change status.txt from v1 to v2 for this release.",
    phase: "build",
    reply:
      "I pinned specification revision 1. API worktree preparation needs attention. Desktop is already ready.",
  },
  {
    title: "Harden search indexing",
    request: "Make cancellation safe during an index refresh.",
    phase: "verify",
    reply: "Verify is checking that cancellation clears the stale progress row.",
  },
  {
    title: "Ship the CLI update",
    request: "Review the CLI update for API and Desktop.",
    phase: "in_review",
    reply: "Both projects passed Verify. The reviewed changes are ready for your merge decision.",
  },
  {
    title: "Publish release notes",
    request: "Publish the reviewed release notes.",
    phase: "done",
    reply:
      "The release notes were reviewed and merged. You can still inspect the conversation and Work Slices.",
  },
] satisfies Array<{ title: string; request: string; phase: Mission["phase"]; reply: string }>;

const failureChoices: { code: BuildPreparationError; title: string }[] = [
  { code: "project_unavailable", title: "Missing checkout" },
  { code: "base_changed", title: "Approved base changed" },
  { code: "branch_taken", title: "Managed branch already in use" },
  { code: "path_taken", title: "Worktree path occupied" },
  { code: "git_failed", title: "Git preparation failed" },
  { code: "projection_failed", title: "Specification files could not be written" },
  { code: "host_interrupted", title: "Preparation interrupted" },
  { code: "worktree_changed", title: "Worktree changed" },
];

export const scenarios = [
  { value: "captain", title: "Captain · release planning", mission: -1 },
  ...missionSeeds.map((seed, mission) => ({
    value: `mission-${mission}`,
    title: seed.title,
    mission,
  })),
  { value: "prepare", title: "Build · preparing worktrees", mission: 2 },
  ...failureChoices.map((failure) => ({
    value: failure.code,
    title: "Build · " + failure.title,
    mission: 2,
  })),
  { value: "permission", title: "Worker · waiting for permission", mission: 1 },
  { value: "denied", title: "Worker · permission denied", mission: 1 },
  { value: "expired", title: "Worker · permission expired", mission: 1 },
  { value: "worker-stop", title: "Worker · interrupted attempt", mission: 1 },
  { value: "spec-conflict", title: "Specify · stale revision", mission: 0 },
  { value: "rework", title: "Verify · changes requested", mission: 3 },
  { value: "rework-running", title: "Build · rework round", mission: 3 },
  { value: "verified", title: "Review · verification passed", mission: 3 },
  { value: "merge-conflict", title: "Review · merge conflict", mission: 4 },
  { value: "partial", title: "Review · partial merge", mission: 4 },
  { value: "merged-cli", title: "Done · CLI merge recovered", mission: 4 },
  { value: "unavailable", title: "Captain · runtime unavailable", mission: -1 },
] as const;

export type Scenario = (typeof scenarios)[number];
type Seed = {
  mission: Mission;
  specification: MissionSpecification;
  build: BuildPreparation;
  turns: MissionTurn[];
  version: number;
};

const activity = (
  tool: string,
  seconds: number,
  status: "completed" | "failed" | "interrupted" = "completed",
): ChatActivity => ({
  started_ms: 1000,
  ended_ms: 1000 + seconds * 1000,
  calls: [
    { ordinal: 1, kind: "other", name: "list_missions", path: null, status: "completed" },
    { ordinal: 2, kind: "other", name: tool, path: null, status },
  ],
  truncated: false,
});

function makeMission(seed: (typeof missionSeeds)[number], index: number): Seed {
  const mission_id = id(100 + index);
  const conversation_id = id(200 + index);
  const turn: MissionTurn = {
    turn_id: id(300 + index),
    request_id: id(400 + index),
    origin: "message",
    user_text: seed.request,
    assistant_text: seed.reply,
    status: "completed",
    error_code: null,
    selection: leader,
    activity: activity("explore", 6),
  };
  return {
    mission: {
      ...base,
      mission_id,
      conversation_id,
      proposal_id: id(500 + index),
      proposal_revision: 1,
      phase: seed.phase,
      projects: repos,
      leader_selection: leader,
      brief: {
        title: seed.title,
        objective: seed.request,
        constraints: ["Keep the release scope small."],
        acceptance_criteria: [seed.request],
        exploration_ids: [],
      },
      leader_attempt: {
        attempt_id: id(600 + index),
        status: "completed",
        error_code: null,
        assistant_text: "The release scope is ready to review.",
      },
    },
    specification: {
      mission_id,
      approved_revision: seed.phase === "specify" ? null : 1,
      current: {
        mission_id,
        revision: 1,
        origin: "user",
        source_turn_id: null,
        content: {
          markdown: seed.request,
          projects: [{ project_id: repos[0].project_id, markdown: "Run the focused API checks." }],
        },
      },
    },
    build: {
      mission_id,
      build_id: id(700 + index),
      specification_revision: 1,
      status: "ready",
      error_code: null,
      projects: repos.map((project) => ({
        project_id: project.project_id,
        base_branch: project.base_branch,
        base_commit: project.base_commit,
        branch: `sakti/m/${mission_id}/${project.project_id}`,
        path: `/demo/missions/${mission_id}/worktrees/${project.project_id}`,
        status: "ready",
        error_code: null,
      })),
    },
    turns: [turn],
    version: 1,
  };
}

function markPreparation(seed: Seed, code: BuildPreparationError) {
  seed.build.status = code === "host_interrupted" ? "interrupted" : "failed";
  seed.build.error_code = code;
  seed.build.projects[0] = {
    ...seed.build.projects[0],
    status: "needs_attention",
    error_code: code,
  };
}

function prepare(seed: Seed) {
  seed.build = {
    ...seed.build,
    status: "preparing",
    error_code: null,
    projects: seed.build.projects.map((p) =>
      p.status === "ready" ? p : { ...p, status: "creating", error_code: null },
    ),
  };
}
function ready(seed: Seed) {
  seed.build = {
    ...seed.build,
    status: "ready",
    error_code: null,
    projects: seed.build.projects.map((p) => ({ ...p, status: "ready", error_code: null })),
  };
}

export function createReleasePreview(scenario: Scenario) {
  const seeds = missionSeeds.map(makeMission);
  const audit = seeds[0];
  const status = seeds[2];
  markPreparation(status, "project_unavailable");
  const failure = failureChoices.find(({ code }) => code === scenario.value);
  if (failure) markPreparation(status, failure.code);
  if (scenario.value === "prepare") prepare(status);
  if (scenario.value === "spec-conflict")
    audit.specification.current = { ...audit.specification.current!, revision: 2 };
  if (scenario.value === "rework")
    seeds[3].turns[0].assistant_text =
      "Verify found that cancelling a refresh leaves a stale progress row. Round 2 will fix the cancellation path.";
  if (scenario.value === "rework-running") {
    seeds[3].mission.phase = "build";
    seeds[3].turns[0].assistant_text =
      "Round 2 is running. The Worker is adding a focused regression test for cancellation.";
  }
  if (scenario.value === "verified") {
    seeds[3].mission.phase = "in_review";
    seeds[3].turns[0].assistant_text =
      "Verify passed after the rework. The reviewed snapshot is ready to merge.";
  }
  if (scenario.value === "merge-conflict")
    seeds[4].turns[0].assistant_text =
      "The API branch changed after review. Resolve the conflict in the CLI command registry before retrying.";
  if (scenario.value === "partial")
    seeds[4].turns[0].assistant_text =
      "API merged. Desktop still has a lockfile conflict and needs a separate retry.";
  if (scenario.value === "merged-cli") {
    seeds[4].mission.phase = "done";
    seeds[4].turns[0].assistant_text =
      "The Desktop conflict was resolved. API and Desktop are both merged.";
  }
  let workerState =
    scenario.value === "permission"
      ? "The fixture generator is waiting for permission."
      : scenario.value === "denied"
        ? "Permission was denied. I can continue using the checked-in fixtures."
        : scenario.value === "expired"
          ? "The permission request expired. I’ll wait for another decision."
          : scenario.value === "worker-stop"
            ? "The provider disconnected after I reproduced the export cancellation crash."
            : "I reproduced the crash when cancelling an export. I’m updating the cancellation path and running the focused tests.";
  let permissionPending = scenario.value === "permission";
  let proposal: Proposal = {
    proposal_id: audit.mission.proposal_id,
    origin_request_id: id(11),
    revision: 1,
    status: "draft",
    brief: audit.mission.brief,
    projects: repos,
    leader_selection: null,
    mission_id: null,
  };
  const planTurn = (
    request_id: string,
    user_text: string,
    assistant_text: string,
    extra: Partial<PlanTurn> = {},
  ): PlanTurn => ({
    request_id,
    user_text,
    assistant_text,
    status: "completed",
    error_code: null,
    project_scope: [],
    exploration_id: null,
    ...extra,
  });
  const plan: PlanTurn[] = [
    planTurn(
      exploration.request_id,
      "Help me get API and Desktop ready to ship. Check what’s risky.",
      "I checked both projects. The export cancellation path, audit coverage, and CLI rollout are the main release risks.",
      {
        exploration_id: exploration.exploration_id,
        project_scope: exploration.project_scope,
        activity: {
          ...activity("explore", 129),
          started_ms: new Date(2026, 3, 24, 21, 4, 51).getTime(),
          ended_ms: new Date(2026, 3, 24, 21, 7).getTime(),
          thinking: "I’ll check the API and Desktop release blockers before proposing work.",
          calls: [
            {
              ordinal: 1,
              kind: "search",
              name: "explore",
              path: null,
              status: "completed",
              explore_run: {
                id: id(8010),
                title: "API release checks",
                task: "Inspect the API release checklist and flag blockers for Captain.",
                reply:
                  "**Export cancellation is the main blocker.** The API leaves an export job active after cancellation. The audit event schema is documented and ready for review.",
                status: "completed",
              },
            },
            { ordinal: 2, kind: "read", path: "docs/release.md", status: "completed" },
            { ordinal: 3, kind: "read", path: "desktop/release.md", status: "interrupted" },
            {
              ordinal: 4,
              kind: "search",
              name: "explore",
              path: null,
              status: "completed",
              explore_run: {
                id: id(8011),
                title: "Desktop release checks",
                task: "Review Desktop integration risks for this release.",
                reply:
                  "**Desktop is waiting on the API fix.** The CLI packaging changes and the review notes are ready.",
                status: "completed",
              },
            },
          ],
        },
      },
    ),
    planTurn(
      id(11),
      "Start with an audit trail for sign-in and role changes.",
      "I staged a Mission for the audit events. The specification will pin the event schema and retention rules.",
      { activity: activity("create_mission", 4) },
    ),
    planTurn(id(12), "Compare the Desktop release scripts.", "", {
      status: "failed",
      error_code: "harness_timeout",
      activity: activity("explore", 5, "interrupted"),
    }),
    planTurn(
      id(13),
      "Where does the rest of the release stand?",
      "Export is in Build, search is in Verify, and the CLI update is ready to review. Release notes have already merged.",
    ),
  ];
  if (scenario.value === "unavailable")
    plan.push(
      planTurn(id(14), "Check the release one more time.", "", {
        status: "failed",
        error_code: "harness_unavailable",
      }),
    );
  const turnsByAttempt = new Map<
    string,
    { messages: object[]; replies: object[]; closed: boolean }
  >();
  const activeAttempt = (seed: Seed) => id(800 + seeds.indexOf(seed));
  const oldAttempt = (seed: Seed) => id(900 + seeds.indexOf(seed));
  function workerChat(seed: Seed, attempt: string) {
    const prior = turnsByAttempt.get(attempt);
    if (prior) return prior;
    const historical = attempt === oldAttempt(seed);
    const snapshot = {
      messages: [],
      closed: historical || scenario.value === "worker-stop" || seed.mission.phase === "done",
      replies: [
        {
          generation: 1,
          message_sequence: null,
          text: historical
            ? "The provider dropped the connection. The reproduction is in the API fixture."
            : workerState,
          running: false,
          error_code: historical ? "host_interrupted" : null,
          activity: historical
            ? { ...activity("run_tests", 8, "interrupted"), ended_ms: null }
            : ({
                ...activity("run_tests", 7),
                calls: [
                  { ordinal: 1, kind: "read", path: "src/export.ts", status: "completed" },
                  { ordinal: 2, kind: "edit", path: "src/export.ts", status: "completed" },
                  {
                    ordinal: 3,
                    kind: "command",
                    name: "run_tests",
                    path: null,
                    status: "completed",
                  },
                ],
              } satisfies ChatActivity),
        },
      ],
    };
    turnsByAttempt.set(attempt, snapshot);
    return snapshot;
  }
  const respond = (body: unknown, status = 200) =>
    new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });
  const missing = (code: string) => respond({ code }, 404);

  const receipts = new Map<string, { payload: string; turn: MissionTurn }>();
  const fetch: typeof globalThis.fetch = async (input, init) => {
    const address = String(input);
    if (!address.startsWith(hostOrigin + "/v1/")) return missing("preview_route_unavailable");
    const [path, query = ""] = address.slice(hostOrigin.length).split("?");
    const method = init?.method ?? "GET";
    const body = typeof init?.body === "string" ? JSON.parse(init.body) : {};
    if (path === "/v1/health") return respond({ protocol_version: 1, status: "ok" });
    if (path === "/v1/plan" && method === "GET")
      return respond({ turns: plan, models: { scoped: leader, unscoped: leader } });
    if (path === "/v1/plan/turns" && method === "POST") {
      const running = planTurn(body.request_id, body.text, "", { status: "running" });
      plan.push(running);
      setTimeout(() => {
        running.assistant_text =
          "I’ll keep that with the release plan and check it against the Mission scope.";
        running.activity = activity("list_missions", 2);
      }, 500);
      setTimeout(() => {
        running.status = "completed";
      }, 1500);
      return respond(running, 202);
    }
    if (path === `/v1/explorations/${exploration.exploration_id}`) return respond(exploration);
    if (path === "/v1/projects")
      return respond({
        projects: repos.map((p) => ({
          project_id: p.project_id,
          name: p.name,
          root_path: `/demo/${p.name.toLowerCase()}`,
        })),
      });
    if (path === "/v1/agents")
      return respond({
        agents: catalog.agents.map((agent) => ({
          ...agent,
          models: [{ model_id: "devstral-2", name: "Devstral 2" }],
        })),
      });
    if (path === "/v1/agent-preferences")
      return respond({ ...preferences, default_selection: leader, plan_selection: leader });
    if (path === "/v1/agent-profiles") return respond({ profiles: [] });
    if (path === "/v1/mission-proposals")
      return respond({ proposals: [proposal], next_cursor: null });
    if (path === `/v1/mission-proposals/${proposal.proposal_id}`) return respond(proposal);
    if (path === `/v1/mission-proposals/${proposal.proposal_id}/approval` && method === "POST") {
      audit.mission.leader_selection = body.leader_selection;
      audit.turns[0].selection = body.leader_selection;
      proposal = { ...proposal, status: "approved", mission_id: audit.mission.mission_id };
      return respond({ proposal, mission: audit.mission }, 201);
    }
    if (path === "/v1/missions") {
      const boards = {
        specify: "todo",
        build: "in_progress",
        verify: "in_progress",
        in_review: "in_review",
        done: "done",
      };
      return respond({
        cards: seeds.map(({ mission, build }) => ({
          mission_id: mission.mission_id,
          title: mission.brief.title,
          column: boards[mission.phase],
          phase: mission.phase,
          projects: mission.projects,
          needs_attention:
            !!build.error_code ||
            (mission === seeds[4].mission &&
              ["partial", "merge-conflict"].includes(scenario.value)),
        })),
        next_cursor: null,
      });
    }
    const match = path.match(/^\/v1\/missions\/([^/]+)(?:\/(.*))?$/);
    const seed = seeds.find(({ mission }) => mission.mission_id === match?.[1]);
    if (!seed) return missing("preview_route_unavailable");
    const { mission, specification } = seed;
    const suffix = match?.[2] ?? "";
    if (!suffix) return respond(mission);
    if (suffix === "lifecycle")
      return mission.phase === "specify"
        ? missing("build_not_found")
        : respond({
            phase: mission.phase,
            version: seed.version,
            round: scenario.value === "rework" ? 2 : 1,
            review_id: null,
            build: {
              mission_id: mission.mission_id,
              build_id: seed.build.build_id,
              spec_revision: seed.build.specification_revision,
            },
          });
    if (suffix === "conversation")
      return respond({
        mission_id: mission.mission_id,
        conversation_id: mission.conversation_id,
        can_message_leader: mission.phase !== "in_review" && mission.phase !== "done",
        default_selection: seed.turns.at(-1)?.selection ?? mission.leader_selection,
        turns: [
          {
            turn_id: mission.conversation_id,
            request_id: null,
            origin: "approval",
            user_text: mission.brief.objective,
            assistant_text: mission.leader_attempt.assistant_text,
            status: "completed",
            error_code: null,
            selection: mission.leader_selection,
          },
          ...seed.turns,
        ],
      });
    if (suffix === "turns" && method === "POST") {
      const payload = JSON.stringify([mission.mission_id, body]);
      const previous = receipts.get(body.request_id);
      if (previous)
        return previous.payload === payload
          ? respond(previous.turn)
          : respond({ code: "request_id_conflict" }, 409);
      if (mission.phase === "in_review" || mission.phase === "done")
        return respond({ code: "leader_messaging_closed" }, 409);
      if (seed.turns.some((t) => t.status === "queued" || t.status === "running"))
        return respond({ code: "conversation_busy" }, 409);
      const turn: MissionTurn = {
        turn_id: crypto.randomUUID(),
        request_id: body.request_id,
        origin: "message",
        user_text: body.text,
        assistant_text: "",
        status: "queued",
        error_code: null,
        selection: body.selection ?? seed.turns.at(-1)?.selection ?? mission.leader_selection,
      };
      receipts.set(body.request_id, { payload, turn });
      seed.turns.push(turn);
      setTimeout(() => {
        turn.status = "completed";
        turn.assistant_text =
          mission.phase === "specify"
            ? "I added that requirement to the conversation. The saved specification is available for review."
            : "Your feedback is in our conversation. The approved Build has not changed.";
      }, 1000);
      return respond(turn, 202);
    }
    if (suffix === "specification" && method === "PUT") {
      if (body.expected_revision !== specification.current?.revision)
        return respond({ code: "specification_conflict", current: specification }, 409);
      specification.current = {
        mission_id: mission.mission_id,
        revision: body.expected_revision + 1,
        origin: "user",
        source_turn_id: null,
        content: body.content,
      };
      return respond(specification.current, 201);
    }
    if (suffix === "specification/approval" && method === "POST") {
      specification.approved_revision = specification.current?.revision ?? null;
      return respond(specification.current);
    }
    if (suffix === "specification") return respond(specification);
    if (suffix.startsWith("specification/revisions/")) return respond(specification.current);
    if (suffix === "build-preview")
      return respond({
        mission_id: mission.mission_id,
        specification: specification.current,
        projects: repos,
      });
    if (suffix === "build/retry" || (suffix === "build" && method === "POST")) {
      if (mission.phase === "specify") {
        mission.phase = "build";
        seed.version++;
        seed.build.specification_revision = specification.current?.revision ?? 1;
        seed.build.projects = seed.build.projects.map((p) => ({ ...p, status: "pending" }));
      }
      prepare(seed);
      setTimeout(() => ready(seed), 1800);
      return respond(seed.build, 202);
    }
    if (suffix === "build")
      return mission.phase === "specify" ? missing("build_not_found") : respond(seed.build);
    if (suffix === "work-slices") {
      const slices: WorkSlice[] = [
        {
          id: "api",
          title: "API implementation",
          project_id: repos[0].project_id,
          depends_on: [],
          state:
            seed.build.status === "failed"
              ? "blocked"
              : mission.phase === "done"
                ? "completed"
                : "prepared",
          attempt:
            seed.build.status === "failed"
              ? null
              : {
                  attempt_id: activeAttempt(seed),
                  error_code: scenario.value === "worker-stop" ? "host_interrupted" : null,
                },
        },
        {
          id: "desktop",
          title: "Desktop integration",
          project_id: repos[1].project_id,
          depends_on: ["api"],
          state: mission.phase === "done" ? "completed" : "waiting",
          attempt: null,
        },
      ];
      return respond({ build_id: seed.build.build_id, graph_state: "ready", slices });
    }
    const sub = suffix.match(/^work-slices\/([^/]+)\/(.+)$/);
    if (sub) {
      const [, slice, route] = sub;
      const identity = {
        mission_id: mission.mission_id,
        build_id: seed.build.build_id,
        slice_id: slice,
      };
      if (route === "attempts") {
        const summary = (attempt_id: string, worker_state: string) => ({
          attempt_id,
          preparation_state: "prepared",
          worker_state,
          integrated: false,
          error_code: null,
        });
        return respond({
          ...identity,
          current: summary(activeAttempt(seed), "running"),
          previous: [summary(oldAttempt(seed), "interrupted")],
          next_cursor: null,
        });
      }
      const attempt = query.match(/(?:^|&)attempt_id=([^&]+)/)?.[1] ?? activeAttempt(seed);
      const chat = workerChat(seed, attempt);
      if (route === "chat")
        return respond({
          ...identity,
          attempt_id: attempt,
          chat_state: chat.closed ? "closed" : "open",
          can_send: !chat.closed,
          messages: chat.messages,
          replies: chat.replies,
          next_message_cursor: null,
          next_reply_cursor: null,
        });
      if (route === "chat/messages" && method === "POST") {
        const sequence = chat.messages.length + 1;
        const queued = {
          ...body,
          attempt_id: attempt,
          sequence,
          status: "queued",
          reply_generation: null,
        };
        chat.messages.push(queued);
        setTimeout(() => {
          Object.assign(queued, { status: "replied", reply_generation: sequence + 1 });
          chat.replies.push({
            generation: sequence + 1,
            message_sequence: sequence,
            text: "I ran the focused tests in the simulated worktree.",
            running: false,
            error_code: null,
          });
        }, 800);
        return respond(queued, 202);
      }
      if (route === "chat/finish" && method === "POST") {
        chat.closed = true;
        return respond(body, 202);
      }
    }
    return missing("preview_route_unavailable");
  };
  return {
    fetch,
    initialMission: seeds[scenario.mission]?.mission.mission_id ?? "",
    permissionPending,
    changePermission(allowed: boolean) {
      permissionPending = false;
      workerState = allowed
        ? "Permission granted. I ran the fixture generator and resumed the focused tests."
        : "Permission denied. I’ll continue with the checked-in fixtures.";
      for (const [key, chat] of turnsByAttempt)
        if (key === activeAttempt(seeds[1])) Object.assign(chat.replies[0], { text: workerState });
    },
  };
}
