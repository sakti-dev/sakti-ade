import preferences from "~/fixtures/protocol/agent/preferences.json";
import base from "~/fixtures/protocol/mission/mission.json";
import exploration from "~/fixtures/protocol/exploration/completed.json";
import type { BuildPreparation, BuildPreparationError } from "~/contracts/build";
import type { ChatActivity } from "~/contracts/chat";
import type { StreamFrame, StreamTarget } from "~/domains/chat/stream-wire";
import type { AgentSelection } from "~/contracts/agent-selection";
import { isPermissionMode, type PermissionMode } from "~/contracts/permission-mode";
import type { WorkerMessage, WorkerReply } from "~/domains/workers/chat/wire";
import type { MissionSpecification, MissionTurn } from "~/contracts/specify";
import type { PlanTurn } from "~/domains/captain/plan-api";
import type { AgentCatalog } from "~/domains/agents/api";
import type { Mission, Proposal } from "../wire";
import { hostOrigin } from "~/shared/host/host-connection";
import type { WorkSlice } from "../work-slices/work-slices";

const id = (n: number) => `00000000-1111-4111-8111-${String(n).padStart(12, "0")}`;
const repos = base.projects;
const leader = {
  profile_id: null,
  configuration: { agent_id: "mistral-vibe", model: "devstral-2", options: {} },
};
const catalog: AgentCatalog = {
  agents: [
    {
      agent_id: "mistral-vibe",
      name: "Mistral Vibe",
      availability: "available",
      models: [{ model_id: "devstral-2", name: "Devstral 2" }],
      options: [],
    },
    {
      agent_id: "codex",
      name: "Codex",
      availability: "available",
      models: [
        { model_id: "gpt-6-luna", name: "GPT-6 Luna" },
        { model_id: "gpt-6-astra", name: "GPT-6 Astra" },
      ],
      options: [{ option_id: "reasoning_effort", name: "Reasoning", values: ["low", "high"] }],
    },
    {
      agent_id: "pi",
      name: "Pi",
      availability: "available",
      models: [{ model_id: "kei/gpt-6-luna", name: "GPT-6 Luna" }],
      options: [{ option_id: "thinking_level", name: "Thinking", values: ["low", "high"] }],
    },
    {
      agent_id: "antigravity",
      name: "Google Antigravity",
      availability: "unsupported",
      models: [],
      options: [],
    },
  ],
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

const auditReferences = [
  {
    id: "proposal",
    source: {
      kind: "project",
      project_id: repos[0].project_id,
      path: "openspec/changes/audit-events/proposal.md",
    },
    purpose: "context",
    text: "# Audit events\n\nRecord sign-in and role changes before release.",
  },
  {
    id: "requirements",
    source: {
      kind: "project",
      project_id: repos[0].project_id,
      path: "openspec/changes/audit-events/specs/audit/spec.md",
    },
    purpose: "acceptance_criteria",
    text: "# Audit requirements\n\nRetain audit events for 90 days.",
  },
  {
    id: "desktop-plan",
    source: { kind: "project", project_id: repos[1].project_id, path: "docs/audit-events-plan.md" },
    purpose: "implementation_plan",
    text: "# Desktop audit plan\n\nAdd an integration test for role changes.",
  },
].map((reference) => ({
  ...reference,
  audience_project_ids: [],
  version: {
    kind: "git",
    commit: repos.find((repo) => repo.project_id === reference.source.project_id)!.base_commit,
  },
}));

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
  { value: "worker-switch", title: "Worker · model switch and handoff", mission: 1 },
  { value: "spec-conflict", title: "Specify · stale revision", mission: 0 },
  { value: "rework", title: "Verify · changes requested", mission: 3 },
  { value: "rework-running", title: "Build · rework round", mission: 3 },
  { value: "verified", title: "Review · verification passed", mission: 3 },
  { value: "merge-conflict", title: "Review · merge conflict", mission: 4 },
  { value: "partial", title: "Review · partial merge", mission: 4 },
  { value: "merged-cli", title: "Done · CLI merge recovered", mission: 4 },
  { value: "unavailable", title: "Captain · runtime unavailable", mission: -1 },
  { value: "onboarding-ready", title: "Onboarding · reviewed files", mission: -1 },
  { value: "onboarding-permission", title: "Onboarding · waiting for permission", mission: -1 },
  { value: "onboarding-no-changes", title: "Onboarding · no file changes", mission: -1 },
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
  const onboardingId = id(199);
  const reviewId = id(198);
  const onboardingProject = {
    project_id: repos[0].project_id,
    name: repos[0].name,
    root_path: "/demo/api",
  };
  const onboarding = scenario.value.startsWith("onboarding-");
  const noOnboardingChanges = scenario.value === "onboarding-no-changes";
  const onboardingPermissionScenario = scenario.value === "onboarding-permission";
  const onboardingAttempt = onboardingPermissionScenario ? id(196) : onboardingId;
  let onboardingWaiting = onboardingPermissionScenario;
  let onboardingFollowUp = "";
  let onboardingDone = false;
  let onboardingPermission: PermissionMode = "accept_edits";
  let planPermission: PermissionMode = "accept_edits";
  const planPermissionDelay = scenario.value === "captain";
  const onboardingMission = () => ({
    mission_id: onboardingId,
    workflow: "onboarding",
    title: "Project Onboarding",
    project: onboardingProject,
    phase: onboardingDone ? "done" : "onboarding",
  });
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
  let permissionResult: "approved" | "approved_for_session" | "denied" | undefined;
  const permissionId = id(1800);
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
                provider: "pi",
                model: "kei/release-review",
                task: "Inspect the API release checklist and flag blockers for Captain.",
                reply:
                  "**Export cancellation is the main blocker.** The API leaves an export job active after cancellation. The audit event schema is documented and ready for review.",
                status: "completed",
              },
            },
            {
              ordinal: 2,
              kind: "read",
              path: "docs/release.md",
              status: "completed",
              detail_preview: "API release checklist",
            },
            {
              ordinal: 3,
              kind: "read",
              path: "desktop/release.md",
              status: "interrupted",
              detail_preview: "Read stopped before the result arrived.",
            },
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
  type PreviewWorkerChat = {
    messages: WorkerMessage[];
    replies: WorkerReply[];
    closed: boolean;
    paused: boolean;
    selection: AgentSelection;
    helpRequested: boolean;
  };
  const turnsByAttempt = new Map<string, PreviewWorkerChat>();
  const activeAttempt = (seed: Seed) => id(800 + seeds.indexOf(seed));
  const oldAttempt = (seed: Seed) => id(900 + seeds.indexOf(seed));
  function workerChat(seed: Seed, attempt: string) {
    const prior = turnsByAttempt.get(attempt);
    if (prior) return prior;
    const historical = attempt === oldAttempt(seed);
    const snapshot: PreviewWorkerChat = {
      messages: [],
      closed: historical || scenario.value === "worker-stop" || seed.mission.phase === "done",
      paused: false,
      selection: {
        profile_id: null,
        configuration: {
          agent_id: "codex",
          model: "gpt-6-luna",
          options: { reasoning_effort: "low" },
        },
      },
      helpRequested: false,
      replies: [
        {
          generation: 1,
          operation_id: previewWorkerOperation(attempt, 1),
          message_sequence: null,
          text: historical
            ? "The provider dropped the connection. The reproduction is in the API fixture."
            : workerState,
          running: !historical && seed === seeds[1] && permissionPending,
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
  function drainWorker(chat: PreviewWorkerChat, attempt: string) {
    if (
      chat.paused ||
      chat.replies.some(({ running }) => running) ||
      chat.messages.some(({ status }) => status === "dispatching")
    )
      return;
    const next = chat.messages.find(({ status }) => status === "queued");
    if (!next) return;
    next.status = "dispatching";
    setTimeout(() => {
      if (chat.paused) {
        next.status = "queued";
        return;
      }
      const from = chat.selection;
      const to = next.selection;
      if (to) chat.selection = to;
      next.status = "replied";
      next.reply_generation = chat.replies.length + 1;
      chat.replies.push({
        generation: next.reply_generation,
        operation_id: previewWorkerOperation(attempt, next.reply_generation),
        message_sequence: next.sequence,
        text: "I ran the focused tests in the simulated worktree.",
        running: false,
        error_code: null,
        model_change: to ? { from, to } : undefined,
      });
      drainWorker(chat, attempt);
    }, 800);
  }
  const respond = (body: unknown, status = 200) =>
    new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });
  const settle = (body: unknown, ms: number) =>
    new Promise<Response>((resolve) => setTimeout(() => resolve(respond(body)), ms));
  const missing = (code: string) => respond({ code }, 404);

  const receipts = new Map<string, { payload: string; turn: MissionTurn }>();
  const scriptRuns = new Map<
    string,
    {
      script_id: string;
      run_id: string;
      name: string;
      command: string;
      state: "running" | "stopped";
      exit_code: null;
      output: string;
    }
  >();
  // Context uses the same operation identity and cursor shapes as the Host.
  const previewWorkerOperation = (attempt: string, generation: number) =>
    id(100_000 + Number(attempt.slice(-6)) * 100 + generation);
  const onboardingReply = noOnboardingChanges
    ? "We agreed the existing instructions and scripts already match the Project."
    : "I updated the agreed instructions and added the check script in the onboarding worktree.";

  function changePermission(result: NonNullable<typeof permissionResult>) {
    permissionPending = false;
    permissionResult = result;
    workerState =
      result !== "denied"
        ? "Permission granted. I ran the fixture generator and resumed the focused tests."
        : "Permission denied. I’ll continue with the checked-in fixtures.";
    const attempt = activeAttempt(seeds[1]);
    const chat = turnsByAttempt.get(attempt);
    const initial = chat?.replies[0];
    if (initial) Object.assign(initial, { text: workerState, running: false });
    if (chat) drainWorker(chat, attempt);
  }

  function stream(target: StreamTarget) {
    const events: StreamFrame[] = [];
    function turn(
      turn_id: string,
      text: string,
      status: string,
      evidence?: ChatActivity,
      label?: string,
      progress?: string,
      permission = false,
    ) {
      if (status === "queued") return;
      const started = permission ? permissionStarted : evidence?.started_ms || 1000;
      const emit = (event: StreamFrame["event"], ts_ms = started) =>
        events.push({ ...target, seq: events.length + 1, turn_id, ts_ms, event });
      emit({ type: "turn_started" });
      if (progress) emit({ type: "text_delta", delta: progress });
      if (evidence?.thinking) emit({ type: "thinking_delta", delta: evidence.thinking });
      if (label)
        emit({
          type: "script_updated",
          script: {
            script_id: turn_id,
            label,
            code:
              (evidence?.calls ?? [])
                .filter((call) => call.kind === "read" && call.path)
                .map((call) => "await tools.read({ path: " + JSON.stringify(call.path) + " });")
                .join("\n") || "return await tools.list_missions({});",
            status: "completed",
          },
        });
      for (const tool of evidence?.calls ?? []) {
        if (tool.explore_run) continue;
        if (permission && tool.kind === "command") continue;
        if (tool.kind === "command") emit({ type: "tool_dispatched", ordinal: tool.ordinal });
        emit({ type: "tool_finished", tool: { ...tool, name: tool.name ?? tool.kind } });
      }
      for (const { explore_run: run } of evidence?.calls ?? []) {
        if (run) emit({ type: "subagent_updated", run });
      }
      if (permission) {
        const tool = {
          ordinal: 3,
          kind: "command",
          name: "bash",
          path: null,
          status: "running",
        } as const;
        const approval = {
          approval_id: permissionId,
          title: "Run fixture generator?",
          summary: "Generate the export test fixtures.",
          scope: target.scope,
          conversation_id: target.id,
          turn_id,
          tool_name: "bash",
          command: "bun run generate-fixtures",
          can_switch_mode: false,
          can_approve_for_session: true,
          status: "pending",
        };
        emit({ type: "tool_started", tool });
        emit({ type: "approval_pending", ordinal: tool.ordinal, approval }, started + 6000);
        if (!permissionResult) return;
        emit(
          { type: "approval_resolved", approval_id: permissionId, status: permissionResult },
          started + 7000,
        );
        if (permissionResult !== "denied") {
          emit({ type: "tool_dispatched", ordinal: tool.ordinal });
          emit({ type: "tool_finished", tool: { ...tool, status: "completed" } });
        }
      }
      if (text) emit({ type: "text_delta", delta: text });
      if (status !== "running")
        emit(
          { type: "turn_finished", status },
          permission ? started + 7000 : (evidence?.ended_ms ?? started + 7000),
        );
    }

    if (target.scope === "plan" && target.id === "captain") {
      plan.forEach((entry, index) =>
        turn(
          entry.request_id,
          entry.assistant_text,
          entry.status,
          entry.activity,
          index === 0 ? "Inspect release readiness" : undefined,
          index === 0
            ? "I’ll review the release notes and ask two Explore agents to check the projects."
            : undefined,
        ),
      );
    } else if (target.scope === "specify") {
      const seed = seeds.find(({ mission }) => mission.conversation_id === target.id);
      if (seed) {
        const kickoff = seed.mission.leader_attempt;
        turn(kickoff.attempt_id, kickoff.assistant_text, kickoff.status);
        for (const entry of seed.turns)
          turn(
            entry.turn_id,
            entry.assistant_text,
            entry.status,
            entry.activity,
            entry.activity ? "Review Mission requirements" : undefined,
          );
      }
    } else if (target.scope === "worker") {
      const seed = seeds.find((item) =>
        [activeAttempt(item), oldAttempt(item)].includes(target.id),
      );
      if (seed) {
        for (const reply of workerChat(seed, target.id).replies) {
          if (!reply.operation_id) continue;
          const permission =
            scenario.value === "permission" &&
            target.id === activeAttempt(seeds[1]) &&
            reply.generation === 1;
          turn(
            reply.operation_id,
            reply.text,
            reply.running ? "running" : reply.error_code ? "failed" : "completed",
            reply.activity,
            reply.activity ? "Inspect the export cancellation path" : undefined,
            undefined,
            permission,
          );
        }
      }
    } else if (target.scope === "onboarding" && target.id === onboardingId) {
      turn(
        onboardingAttempt,
        onboardingReply,
        onboardingWaiting ? "running" : "completed",
        {
          ...activity("inspect_project", 9),
          calls: [{ ordinal: 1, kind: "read", path: "AGENTS.md", status: "completed" }],
        },
        "Review the project instructions",
        undefined,
        onboardingWaiting,
      );
    } else if (target.scope === "subagent") {
      const child = plan
        .flatMap((entry) => entry.activity?.calls ?? [])
        .find((call) => call.explore_run?.id === target.id)?.explore_run;
      if (child)
        turn(
          child.id,
          child.reply,
          child.status,
          {
            ...activity("read", 5),
            calls: [{ ordinal: 1, kind: "read", path: "docs/release.md", status: "completed" }],
          },
          "Read the release checklist",
        );
    }
    return events;
  }
  const permissionStarted = Date.now() - 6000;
  function contextRecord(
    operation: string,
    selection: AgentSelection,
    user: string | null,
    assistant: string,
    status: string,
    instructions: string,
    after: number,
    piSystem = false,
  ) {
    const captured = new Date(2026, 3, 24, 21, 4, 51).getTime();
    const tools = [
      { id: 1, name: "read_file", arguments: { path: "src/export.ts" }, result: { found: true } },
      {
        id: 2,
        name: "verify_export",
        arguments: { suite: "export cancellation" },
        result: { passed: 3 },
      },
    ];
    return respond({
      operation_id: operation,
      transcript: { user, assistant, state: status, error: null },
      prepared_input: {
        selection: selection.configuration,
        captured_ms: captured,
        effective_model: selection.configuration.model,
        host_instructions: instructions,
        adapter_input: piSystem
          ? { instruction_delivery: "pi_system_prompt", session: "new", prompt: user }
          : [
              { type: "text", text: instructions },
              { type: "text", text: user },
            ],
        usage: {
          source: "codex",
          last: {
            totalTokens: 4200,
            inputTokens: 4100,
            outputTokens: 100,
            cachedInputTokens: 2048,
          },
          context_limit: 200000,
        },
      },
      sakti_tool_calls: tools
        .filter((tool) => tool.id > after)
        .slice(0, 1)
        .map((tool) => ({
          ...tool,
          started_ms: captured + 300,
          ended_ms: captured + 500,
          status: "completed",
        })),
      next_after_tool: after < 1 ? 1 : null,
    });
  }
  let scriptGeneration = 0;
  const fetch: typeof globalThis.fetch = async (input, init) => {
    const address = String(input);
    if (!address.startsWith(hostOrigin + "/v1/")) return missing("preview_route_unavailable");
    const [path, query = ""] = address.slice(hostOrigin.length).split("?");
    const method = init?.method ?? "GET";
    const body = typeof init?.body === "string" ? JSON.parse(init.body) : {};
    if (path === "/v1/health") return respond({ protocol_version: 1, status: "ok" });
    const streamPath = path.match(
      /^\/v1\/chat-stream\/(plan|specify|worker|onboarding|subagent)\/([^/]+)$/,
    );
    if (streamPath && method === "GET") {
      const events = stream({ scope: streamPath[1] as StreamTarget["scope"], id: streamPath[2]! });
      return respond({ cursor: events.length, before: null, events });
    }
    if (path === "/v1/codemode/approvals/" + permissionId && method === "POST") {
      if (
        !permissionPending ||
        !["approve_once", "approve_for_session", "deny"].includes(body.decision)
      )
        return respond({ code: "stale_approval" }, 409);
      changePermission(
        body.decision === "approve_once"
          ? "approved"
          : body.decision === "approve_for_session"
            ? "approved_for_session"
            : "denied",
      );
      return respond({ approval_id: permissionId, status: permissionResult });
    }
    const workerContext = path.match(/^\/v1\/conversation-context\/workers\/([^/]+)$/);
    if (workerContext) {
      const attempt = workerContext[1]!;
      const snapshot = turnsByAttempt.get(attempt);
      if (!snapshot) return missing("unknown_attempt");
      const after = Number(new URLSearchParams(query).get("after_generation"));
      return respond({
        operations: snapshot.replies
          .filter(({ generation }) => generation > after)
          .map(({ generation }) => ({
            operation_id: previewWorkerOperation(attempt, generation),
            generation,
          })),
        next_after_generation: null,
      });
    }
    const operationContext = path.match(/^\/v1\/conversation-context\/([^/]+)$/);
    if (operationContext) {
      const operation = operationContext[1]!;
      const after = Number(new URLSearchParams(query).get("after_tool"));
      if (onboarding && operation === onboardingId)
        return contextRecord(
          operation,
          {
            profile_id: null,
            configuration: { agent_id: "pi", model: "fixture/onboarding", options: {} },
          },
          "Investigate this project.",
          onboardingReply,
          "completed",
          "Read Project guidance and confirm the setup with the user.",
          after,
          true,
        );
      const turn = plan.find(({ request_id }) => request_id === operation);
      if (turn)
        return contextRecord(
          operation,
          turn.agent_selection ?? leader,
          turn.user_text,
          turn.assistant_text,
          turn.status,
          "Inspect the release checklist for API and Desktop.",
          after,
        );
      const missionTurn = seeds
        .flatMap(({ turns }) => turns)
        .find(({ turn_id }) => turn_id === operation);
      if (missionTurn)
        return contextRecord(
          operation,
          missionTurn.selection,
          missionTurn.user_text,
          missionTurn.assistant_text,
          missionTurn.status,
          "Use the approved Mission brief to guide the Leader turn.",
          after,
        );
      for (const [attempt, chat] of turnsByAttempt) {
        const reply = chat.replies.find(
          ({ generation }) => previewWorkerOperation(attempt, generation) === operation,
        );
        if (reply) {
          const user = chat.messages.find(({ sequence }) => sequence === reply.message_sequence);
          return contextRecord(
            operation,
            reply.model_change?.to ?? chat.selection,
            user?.text ?? null,
            reply.text,
            reply.running ? "running" : "completed",
            "Apply the export cancellation fix in the API worktree.",
            after,
          );
        }
      }
      return missing("unknown_operation");
    }

    if (path === "/v1/plan" && method === "GET")
      return respond({ turns: plan, models: { scoped: leader, unscoped: leader } });
    if (path === "/v1/plan/permission-mode") {
      if (method === "GET") return respond({ permission_mode: planPermission });
      if (method === "PUT" && isPermissionMode(body.permission_mode)) {
        planPermission = body.permission_mode;
        return planPermissionDelay
          ? settle({ permission_mode: planPermission }, 300)
          : respond({ permission_mode: planPermission });
      }
      return respond({ code: "invalid_request" }, 400);
    }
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
    if (path === "/v1/agents") return respond(catalog);
    if (path === "/v1/agent-preferences")
      return respond({ ...preferences, default_selection: leader, plan_selection: leader });
    if (path === "/v1/agent-profiles") return respond({ profiles: [] });
    if (path === "/v1/mission-proposals")
      return respond({ proposals: [proposal], next_cursor: null });
    if (path === `/v1/mission-proposals/${proposal.proposal_id}`) return respond(proposal);
    if (path === `/v1/mission-proposals/${proposal.proposal_id}/approval` && method === "POST") {
      audit.mission.leader_selection = body.leader_selection;
      if (isPermissionMode(body.permission_mode))
        audit.mission.permission_mode = body.permission_mode;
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
        cards: [
          ...(onboarding
            ? [
                {
                  ...onboardingMission(),
                  column: onboardingDone ? "done" : "in_progress",
                  projects: [onboardingProject],
                  needs_attention: false,
                },
              ]
            : []),
          ...seeds.map(({ mission, build }) => ({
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
        ],
        next_cursor: null,
      });
    }
    const match = path.match(/^\/v1\/missions\/([^/]+)(?:\/(.*))?$/);
    if (onboarding && match?.[1] === onboardingId) {
      const empty = { entries: [], incomplete: false };
      const draftChanges = {
        integrated: empty,
        staged: empty,
        unstaged: {
          incomplete: false,
          entries: noOnboardingChanges
            ? []
            : [
                {
                  path: "AGENTS.md",
                  path_hex: "4147454e54532e6d64",
                  kind: "modified",
                  content: {
                    kind: "text",
                    truncated: false,
                    patch:
                      "diff --git a/AGENTS.md b/AGENTS.md\n--- a/AGENTS.md\n+++ b/AGENTS.md\n@@ -1 +1 @@\n-Run npm test.\n+Run make check.\n",
                  },
                },
              ],
        },
        untracked: {
          incomplete: false,
          entries: noOnboardingChanges
            ? []
            : [
                {
                  path: ".agents/sakti.json",
                  path_hex: "2e6167656e74732f73616b74692e6a736f6e",
                  kind: "added",
                  content: {
                    kind: "text",
                    truncated: false,
                    patch:
                      'diff --git a/.agents/sakti.json b/.agents/sakti.json\nnew file mode 100644\n--- /dev/null\n+++ b/.agents/sakti.json\n@@ -0,0 +1 @@\n+{"scripts": []}\n',
                  },
                },
              ],
        },
      };
      if (!match[2]) return respond(onboardingMission());
      if (method === "GET" && match[2] === "git" && !query) {
        return respond({
          mission_id: onboardingId,
          workflow: "onboarding",
          projects: [
            {
              project_id: onboardingProject.project_id,
              name: onboardingProject.name,
              status: onboardingDone ? "not_ready" : "ready",
              changes: onboardingDone ? null : draftChanges,
              workers: [],
            },
          ],
          incomplete: false,
        });
      }
      if (method === "GET" && match[2] === "projects/" + onboardingProject.project_id + "/files") {
        if (onboardingDone) return respond({ code: "worktree_not_ready" }, 409);
        const source: Record<string, string> = {
          "AGENTS.md": noOnboardingChanges ? "Run npm test.\n" : "Run make check.\n",
          ...(!noOnboardingChanges && {
            ".agents/sakti.json": '{"scripts": []}\n',
            "docs/checks.md": "Run the check script at the repository root.\n",
            ".agents/hooks/check.sh": "make check\n",
          }),
        };
        const path = new URLSearchParams(query).get("path");
        if (path === null) return respond({ paths: Object.keys(source), incomplete: false });
        if (!Object.hasOwn(source, path)) return respond({ code: "file_unreadable" }, 422);
        return respond({ source: source[path] });
      }
      if (match[2] === "onboarding") {
        if (onboardingPermissionScenario && method === "POST" && body.action === "stop") {
          if (!onboardingWaiting || body.attempt !== onboardingAttempt)
            return respond({ message: "Request already ended." }, 409);
          onboardingWaiting = false;
          return respond({ mission_id: onboardingId, status: "stopped" });
        }
        if (onboardingPermissionScenario && method === "POST" && body.action === "message") {
          if (onboardingWaiting || onboardingFollowUp)
            return respond({ message: "This turn cannot accept a message." }, 409);
          onboardingFollowUp = body.text;
          return respond({ mission_id: onboardingId, status: "discussing" }, 202);
        }
        if (method === "POST" && body.action === "set_permission_mode") {
          if (
            !isPermissionMode(body.permission_mode) ||
            onboardingDone ||
            body.attempt !== onboardingAttempt
          )
            return respond({ message: "Could not update permissions." }, 409);
          onboardingPermission = body.permission_mode;
          if (onboardingPermissionScenario)
            return settle({ mission_id: onboardingId, status: "permission_mode_saved" }, 300);
          return respond({ mission_id: onboardingId, status: "permission_mode_saved" });
        }
        if (method === "POST" && body.action === "complete") {
          onboardingDone = true;
          return respond({ mission_id: onboardingId, status: "complete" });
        }
        return respond({
          mission_id: onboardingId,
          session: {
            attempt: onboardingAttempt,
            state: onboardingDone
              ? "done"
              : onboardingWaiting
                ? "running"
                : onboardingPermissionScenario
                  ? "discussing"
                  : "ready",
            permission_mode: onboardingPermission,
            branch: "main",
            notice: null,
            history: [
              {
                turn_id: onboardingId,
                ...(onboardingPermissionScenario ? { continuation_ids: [onboardingAttempt] } : {}),
                user: "Investigate this project.",
                assistant: onboardingReply,
              },
              ...(onboardingFollowUp
                ? [
                    {
                      turn_id: id(197),
                      user: onboardingFollowUp,
                      assistant: "I’ll follow that direction.",
                    },
                  ]
                : []),
            ],
            changes: draftChanges,
          },
        });
      }
    }
    const seed = seeds.find(({ mission }) => mission.mission_id === match?.[1]);
    if (!seed) return missing("preview_route_unavailable");
    const { mission, specification } = seed;
    const suffix = match?.[2] ?? "";
    if (!suffix) return respond(mission);
    if (suffix === "permission-mode") {
      if (method !== "PUT" || !isPermissionMode(body.permission_mode))
        return respond({ code: "invalid_request" }, 400);
      mission.permission_mode = body.permission_mode;
      seed.version++;
      return scenario.value === "permission"
        ? settle({ permission_mode: mission.permission_mode }, 300)
        : respond({ permission_mode: mission.permission_mode });
    }
    if (suffix === "merge") {
      if (method === "POST" && mission.phase === "in_review" && body.review_id === reviewId) {
        mission.phase = "done";
        seed.version++;
        return respond({ request_id: body.request_id }, 202);
      }
      return respond({
        review_id: reviewId,
        state:
          mission.phase === "done"
            ? "done"
            : ["merge-conflict", "partial"].includes(scenario.value)
              ? "needs_attention"
              : "awaiting_approval",
      });
    }
    if (suffix === "scripts") {
      const projects = mission.projects.map((project) => {
        const member = seed.build.projects.find((p) => p.project_id === project.project_id);
        const ready = mission.phase !== "specify" && member?.status === "ready";
        const scripts = ready
          ? ["app", "logs", "test"].map((name) => ({
              id: project.project_id + ":" + name,
              name,
              command: "bun run " + name,
            }))
          : [];
        return {
          id: project.project_id,
          name: project.name,
          directory: ready ? (member?.path ?? null) : null,
          notice: ready ? null : "Sakti can’t access the Project checkout.",
          scripts,
          splits: ready
            ? [{ name: "App + Logs", script_ids: scripts.slice(0, 2).map(({ id }) => id) }]
            : [],
        };
      });
      if (method === "POST") {
        const script = projects
          .flatMap((project) => project.scripts)
          .find(({ id }) => id === body.script_id);
        if (!script) return respond({ error: "unknown" }, 404);
        const key = mission.mission_id + "/" + script.id;
        const old = scriptRuns.get(key);
        if (old && body.action === "stop") {
          old.state = "stopped";
          return respond({ run: old });
        }
        if (old?.state === "running" && body.action === "run") return respond({ run: old });
        const run = {
          script_id: script.id,
          run_id: String(++scriptGeneration),
          name: script.name,
          command: script.command,
          state: "running" as const,
          exit_code: null,
          output: "Running " + script.name + "\n",
        };
        scriptRuns.set(key, run);
        return respond({ run });
      }
      return respond({
        projects,
        runs: [...scriptRuns.entries()]
          .filter(([key]) => key.startsWith(mission.mission_id + "/"))
          .map(([, run]) => run),
      });
    }
    if (suffix === "git") {
      const selection = new URLSearchParams(query);
      const attempt = selection.get("attempt");
      const review = selection.get("review");
      const empty = { entries: [], incomplete: false };
      function changes(stage: "staged" | "unstaged" | "integrated", path: string, source: string) {
        const hex = Array.from(new TextEncoder().encode(path), (byte) =>
          byte.toString(16).padStart(2, "0"),
        ).join("");
        return {
          integrated: empty,
          staged: empty,
          unstaged: empty,
          untracked: empty,
          [stage]: {
            incomplete: false,
            entries: [
              {
                path,
                path_hex: hex,
                kind: "modified",
                content: {
                  kind: "text",
                  truncated: false,
                  patch: `diff --git a/${path} b/${path}\n--- a/${path}\n+++ b/${path}\n@@ -1 +1 @@\n-v1\n+${source}\n`,
                },
              },
            ],
          },
        };
      }
      const attempts = [
        {
          attempt_id: "97c98592-d5d8-4b20-a599-465ebfad5d23",
          title: "Desktop implementation",
          changes: changes("staged", "src/release.ts", "release-v2"),
        },
        {
          attempt_id: "585a7d2b-c325-462c-9955-e3b5bfb6b0e4",
          title: "Release smoke tests",
          changes: changes("unstaged", "src/release.ts", "release-smoke-v2"),
        },
      ];
      return respond({
        mission_id: mission.mission_id,
        incomplete: false,
        projects: mission.projects.map((project, index) => {
          const worktree = seed.build.projects.find(
            (member) => member.project_id === project.project_id,
          );
          const ready = mission.phase !== "specify" && worktree?.status === "ready";
          return {
            project_id: project.project_id,
            name: project.name,
            status: ready ? "ready" : "not_ready",
            changes:
              ready && !attempt
                ? changes("integrated", index === 0 ? "README.md" : "status.txt", "v2")
                : null,
            workers:
              !review && ready && seed === status && index === 1
                ? attempts.filter((item) => !attempt || item.attempt_id === attempt)
                : [],
          };
        }),
      });
    }
    const fileProject = suffix.match(/^projects\/([^/]+)\/files$/)?.[1];
    if (fileProject) {
      const member = seed.build.projects.find((project) => project.project_id === fileProject);
      const project = mission.projects.find(({ project_id }) => project_id === fileProject);
      if (!member || !project) return missing("project_not_in_mission");
      if (mission.phase === "specify" || member.status !== "ready")
        return respond({ code: "worktree_not_ready" }, 409);
      const file = seed === status ? "status.txt" : "README.md";
      const path = new URLSearchParams(query).get("path");
      if (path === null) return respond({ paths: [file], incomplete: false });
      if (path !== file) return respond({ code: "file_unreadable" }, 422);
      return respond({
        source: seed === status ? "v2\n" : mission.brief.title + " · " + project.name,
      });
    }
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
        can_message_leader: true,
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
      if (seed.turns.some((t) => t.status === "queued" || t.status === "running"))
        return respond({ code: "conversation_busy" }, 409);
      const recovery = body.recovery_build_id;
      if (
        recovery &&
        (recovery !== seed.build.build_id ||
          (seed.build.status !== "failed" && seed.build.status !== "interrupted"))
      )
        return respond({ code: "build_recovery_stale" }, 409);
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
      const canRetry = recovery && seed.build.error_code === "host_interrupted";
      setTimeout(() => {
        turn.status = "completed";
        if (canRetry) {
          prepare(seed);
          setTimeout(() => ready(seed), 1800);
          turn.assistant_text = "I restarted Build preparation.";
          return;
        }
        turn.assistant_text = recovery
          ? seed.build.error_code === "project_unavailable"
            ? "Restore the registered API checkout, then I can retry preparation."
            : "Resolve the API worktree issue shown above, then ask me to check again."
          : mission.phase === "specify"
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
    const referenceRevision = /^specification\/revisions\/([1-9]\d*)\/references$/.exec(suffix);
    if (referenceRevision && method === "GET") {
      if (Number(referenceRevision[1]) > (specification.current?.revision ?? 0))
        return missing("specification_not_found");
      return respond({
        references:
          seed === audit
            ? [
                ...auditReferences,
                {
                  id: "retention",
                  source: { kind: "mission", name: "Audit retention notes.md" },
                  purpose: "context",
                  text: "# Retention\n\nKeep this fixture's audit events for 90 days.",
                  audience_project_ids: [],
                  version: { kind: "snapshot", sha256: "a".repeat(64) },
                },
              ]
            : [],
      });
    }
    if (suffix.startsWith("specification/revisions/")) return respond(specification.current);
    if (suffix === "build-preview")
      return respond({
        mission_id: mission.mission_id,
        specification: specification.current,
        projects: repos,
      });
    if (suffix === "build" && method === "POST") {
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
    const workerControl = suffix.match(/^workers\/([^/]+)\/(stop|resume|help)$/);
    if (workerControl && method === "POST") {
      const [, attempt, action] = workerControl;
      if (attempt !== activeAttempt(seed)) return respond({ code: "stale_state" }, 409);
      const chat = workerChat(seed, attempt);
      if (action === "help") chat.helpRequested = true;
      else {
        chat.paused = action === "stop";
        if (!chat.paused) drainWorker(chat, attempt);
      }
      return respond({ request_id: body.request_id }, 202);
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
      if (route === "chat/handoff") {
        if (attempt !== activeAttempt(seed) && attempt !== oldAttempt(seed))
          return missing("attempt_not_found");
        const api = slice === "api";
        const project = repos[api ? 0 : 1];
        const exportFix = seed === seeds[1];
        return respond({
          ...identity,
          attempt_id: attempt,
          handoff: {
            title: api ? "API implementation" : "Desktop integration",
            project_id: project.project_id,
            objective:
              exportFix && api
                ? "Fix the server crash when an export is cancelled."
                : mission.brief.objective,
            depends_on: api ? [] : ["api"],
            requirements: {
              constraints:
                exportFix && api
                  ? ["Keep Desktop changes in the Desktop integration slice."]
                  : mission.brief.constraints,
              acceptance_criteria:
                exportFix && api
                  ? [
                      "Cancelling an active export returns the expected cancellation response.",
                      "Successful exports still complete normally.",
                    ]
                  : mission.brief.acceptance_criteria,
            },
            specification_revision: 1,
            specification: exportFix
              ? "# Fix the export crash\n\nHandle export cancellation without terminating the server."
              : mission.brief.objective,
            project_scope:
              exportFix && api
                ? "Update the API cancellation path and add a regression test."
                : null,
            references:
              exportFix && api
                ? [
                    {
                      id: "cancellation-contract",
                      source: {
                        kind: "project",
                        project_id: project.project_id,
                        path: "docs/export-cancellation.md",
                      },
                      purpose: "implementation_plan",
                      text: "# Export cancellation\n\nReturn the cancellation response after stopping the export job.",
                      version: { kind: "git", commit: project.base_commit },
                    },
                    {
                      id: "cancellation-fixture",
                      source: {
                        kind: "project",
                        project_id: project.project_id,
                        path: "tests/fixtures/cancel-export.json",
                      },
                      purpose: "context",
                      text: '{ "export": "archive", "state": "cancelled" }',
                      version: { kind: "git", commit: project.base_commit },
                    },
                  ]
                : [],
          },
        });
      }
      const chat = workerChat(seed, attempt);
      if (route === "chat")
        return respond({
          ...identity,
          attempt_id: attempt,
          chat_state: chat.closed ? "closed" : "open",
          can_send: !chat.closed && !chat.paused,
          selection: chat.selection,
          user_control:
            attempt === activeAttempt(seed)
              ? {
                  state: chat.paused ? "stopped" : "available",
                  can_stop: !chat.closed && !chat.paused,
                  can_resume: chat.paused,
                  can_request_help: chat.paused && !chat.helpRequested,
                  help_requested: chat.helpRequested,
                }
              : undefined,
          messages: chat.messages,
          replies: chat.replies,
          next_message_cursor: null,
          next_reply_cursor: null,
        });
      if (route === "chat/messages" && method === "POST") {
        if (chat.paused) return respond({ code: "stale_attempt" }, 409);
        const sequence = chat.messages.length + 1;
        const queued: WorkerMessage = {
          ...body,
          attempt_id: attempt,
          sequence,
          status: "queued",
          reply_generation: null,
        };
        chat.messages.push(queued);
        const receipt = respond(queued, 202);
        drainWorker(chat, attempt);
        return receipt;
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
    initialMission: onboarding ? onboardingId : (seeds[scenario.mission]?.mission.mission_id ?? ""),
    stream,
  };
}
