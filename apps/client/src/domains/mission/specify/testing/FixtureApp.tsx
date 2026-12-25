// Test entry only. Transport and state stay alive when the panel unmounts.
import { mount, signal, Text, View } from "nsh";
import { ActionButton } from "~/shared/ui/plan-controls";
import { hostOrigin } from "~/shared/host/host-connection";
import { SpecifyPanel } from "../SpecifyPanel";
import type { ChatDocument } from "~/domains/chat/components/ExploreRunTabs";
import { active, isConversation, isRevision, isScope, isTurn } from "../wire";
import type {
  MissionConversation,
  MissionSpecification,
  MissionTurn,
  SpecificationRevision,
} from "~/contracts/specify";
import approval from "~/fixtures/protocol/mission/approval.json";
import running from "~/fixtures/protocol/specify/conversation.json";
import interrupted from "~/fixtures/protocol/specify/turn-interrupted.json";
import finished from "~/fixtures/protocol/specify/turn-completed.json";
import cancelled from "~/fixtures/protocol/specify/turn-cancelled.json";
import failed from "~/fixtures/protocol/specify/turn-failed.json";
import original from "~/fixtures/protocol/specify/specification.json";
import catalog from "~/fixtures/protocol/agent/catalog.json";
import prefs from "~/fixtures/protocol/agent/preferences.json";
import { orchestrationFixture } from "../../orchestration/testing/fixture";
import type { OrchestrationSubmission } from "../../orchestration/wire";

function FixtureApp() {
  const id = running.mission_id,
    root = "/v1/missions/" + id;
  if (
    !isScope(approval.mission, id) ||
    !isConversation(running, approval.mission) ||
    !isRevision(original.current, approval.mission) ||
    !isTurn(finished) ||
    !isTurn(failed) ||
    !isTurn(cancelled) ||
    !isTurn(interrupted)
  )
    throw new Error("Invalid fixture");
  const seed: MissionConversation = {
    ...running,
    can_message_leader: running.can_message_leader ?? false,
  };
  const fixture: SpecificationRevision = original.current,
    stream = seed.turns[1];
  const done: MissionTurn = finished,
    fail: MissionTurn = failed,
    stopped: MissionTurn = cancelled,
    crash: MissionTurn = interrupted;
  const show = signal(false),
    deny = signal(false),
    document = signal<ChatDocument | null>(null),
    writes = signal<string[]>([]);
  let chat: MissionConversation = { ...seed, turns: seed.turns.slice(0, 1) };
  let permissionTurn: string | undefined;
  let permissionResolved = false;
  let spec: MissionSpecification = { mission_id: id, current: null, approved_revision: null },
    plan: OrchestrationSubmission | null = null,
    stale = false,
    lose = false,
    bad = false,
    hold = false;
  let release: (() => void) | undefined;
  const revisions = new Map<number, SpecificationRevision>(),
    results = new Map<string, { key: string; value: unknown }>();
  function place(turn: MissionTurn) {
    chat = {
      ...chat,
      turns: [...chat.turns.filter((t) => t.turn_id !== turn.turn_id), turn],
      default_selection: turn.selection,
    };
  }
  function update(v: SpecificationRevision) {
    revisions.set(v.revision, v);
    spec = { ...spec, current: v };
  }
  function seedPlan(offset = 0, maxBlocker?: string, drafted = false) {
    if (!spec.current)
      update({
        ...fixture,
        content: {
          ...fixture.content,
          verification_check: {
            script: "scripts/check.sh",
            ...(drafted ? { source: "mission_worktree" as const } : {}),
          },
        },
      });
    const turn = chat.turns[chat.turns.length - 1]?.turn_id;
    if (!turn || !spec.current) return;
    const seeded = orchestrationFixture(spec.current.revision + offset, turn);
    const authorized = deny() && !offset;
    plan = authorized
      ? { ...seeded, approved_mode: "dag" }
      : { ...seeded, max_blocker: maxBlocker };
    if (authorized) spec = { ...spec, approved_revision: seeded.revision };
  }
  // The reviewed revision with the current base tips, as Build previews it.
  function previewValue(reviewed: SpecificationRevision) {
    return {
      mission_id: id,
      specification: reviewed,
      projects: approval.mission.projects.map(({ project_id, name, base_branch, base_commit }) => ({
        project_id,
        name,
        base_branch,
        base_commit,
      })),
    };
  }
  // A reviewed plan authorizes the current revision even before the specification
  // itself is approved, as the Host's preview callback now allows.
  function previewable(reviewed: SpecificationRevision) {
    return (
      spec.approved_revision === reviewed.revision ||
      (plan !== null && plan.revision === reviewed.revision)
    );
  }
  const res = (value: unknown, status = 200) =>
    new Response(JSON.stringify(value), {
      status,
      headers: { "Content-Type": "application/json" },
    });
  globalThis.fetch = async (input, init) => {
    const path = String(input).slice(hostOrigin.length),
      method = init?.method ?? "GET";
    if (!String(input).startsWith(hostOrigin + "/v1/")) throw new Error("Unexpected origin");
    if (method === "GET") {
      if (path === root) {
        if (hold)
          await new Promise<void>((r) => {
            release = r;
          });
        return res({ ...approval.mission, phase: deny() ? "build" : "specify" });
      }
      if (path === root + "/conversation")
        return res(bad ? { ...chat, conversation_id: id } : chat);
      if (path === root + "/specification") return res(spec);
      if (path === root + "/orchestration/submission") return res(plan);
      if (path === root + "/build-preview") {
        const reviewed = spec.current;
        if (!reviewed || !previewable(reviewed))
          return res({ code: "specification_not_approved" }, 422);
        return res(previewValue(reviewed));
      }
      if (path === "/v1/chat-stream/specify/" + seed.conversation_id) {
        const turnId = permissionTurn;
        const event = {
          seq: 1,
          scope: "specify",
          id: seed.conversation_id,
          turn_id: turnId,
          ts_ms: 1,
          event: {
            type: "approval_pending",
            approval: {
              approval_id: "kickoff-bash",
              scope: "specify",
              conversation_id: seed.conversation_id,
              turn_id: turnId,
              title: "Allow bash?",
              summary: "Allow the Leader to inspect the checkout.",
              command: "git status --short",
              status: "pending",
              can_switch_mode: false,
            },
          },
        };
        const events = turnId && !permissionResolved ? [event] : [];
        return res({ cursor: events.length, events });
      }
      if (path.startsWith(root + "/specification/revisions/")) {
        if (path.endsWith("/references")) {
          const revision = revisions.get(Number(path.split("/").at(-2)));
          if (!revision) return res({ code: "specification_not_found" }, 404);
          const check = revision.content.verification_check;
          return res({
            references: [],
            ...(check?.source === "mission_worktree"
              ? {
                  verification_check_snapshot: {
                    project_id: approval.mission.projects[0].project_id,
                    path: check.script,
                    sha256: "a".repeat(64),
                    text: "test -f src/contract.ts",
                  },
                }
              : {}),
          });
        }
        const v = revisions.get(Number(path.split("/").pop()));
        return v ? res(v) : res({ code: "specification_not_found" }, 404);
      }
      if (path === "/v1/agents") return res(catalog);
      if (path === "/v1/agent-preferences") return res(prefs);
      if (path === "/v1/agent-profiles") return res({ profiles: [] });
      throw new Error("Unexpected fixture read");
    }
    if (typeof init?.body !== "string") throw new Error("Missing JSON");
    const body = JSON.parse(init.body),
      key = method + " " + path + " " + init.body;
    writes.update((log) => [...log, key]);
    const prior = results.get(body.request_id);
    if (prior)
      return prior.key === key ? res(prior.value) : res({ code: "request_id_conflict" }, 409);
    if (deny()) return res({ code: "mission_not_in_specify" }, 409);
    let output: unknown,
      status = 200;
    if (method === "POST" && path === "/v1/codemode/approvals/kickoff-bash") {
      if (body.decision !== "approve_once") throw new Error("Unexpected permission decision");
      permissionResolved = true;
      return res({ approval_id: "kickoff-bash", status: "approved" });
    }
    if (method === "POST" && path === root + "/turns") {
      if (chat.turns.some(active)) return res({ code: "conversation_busy" }, 409);
      const t: MissionTurn = {
        ...stream,
        turn_id: crypto.randomUUID(),
        request_id: body.request_id,
        user_text: body.text,
        assistant_text: "",
        status: "queued",
        selection: body.selection ?? chat.default_selection,
      };
      place(t);
      output = t;
      status = 202;
    } else if (method === "POST" && path === root + "/turns/cancel") {
      const target = chat.turns.find((t) => t.turn_id === body.expected_turn_id);
      if (!target || target.origin !== "message" || !active(target))
        return res({ code: "turn_conflict" }, 409);
      const t = { ...target, status: stopped.status, error_code: stopped.error_code };
      place(t);
      output = t;
    } else if (method === "PUT" && path === root + "/specification") {
      if (stale) {
        stale = false;
        update({ ...fixture, revision: (spec.current?.revision ?? 0) + 1 });
      }
      if (body.expected_revision !== (spec.current?.revision ?? 0))
        return res({ code: "specification_conflict", specification: spec }, 409);
      const v = { ...fixture, revision: body.expected_revision + 1, content: body.content };
      update(v);
      output = v;
      status = 201;
    } else if (method === "POST" && path === root + "/specification/approval") {
      if (body.revision !== spec.current?.revision)
        return res({ code: "specification_conflict", specification: spec }, 409);
      spec = { ...spec, approved_revision: body.revision };
      output = spec.current;
    } else if (method === "POST" && path === root + "/build") {
      const reviewed = spec.current;
      if (!reviewed || !previewable(reviewed))
        return res({ code: "specification_not_approved" }, 422);
      if (body.specification_revision !== reviewed.revision)
        return res({ code: "base_changed", preview: previewValue(reviewed) }, 409);
      if (
        plan &&
        (body.submission_id !== plan.submission_id ||
          !["seq", "dag", "max"].includes(body.mode) ||
          !Object.hasOwn(plan.modes, body.mode))
      )
        return res({ code: "orchestration_selection_stale" }, 409);
      if (!Array.isArray(body.projects) || !body.projects.length)
        return res({ code: "invalid_request" }, 400);
      // The Host seals the reviewed revision and the Build in one transaction.
      spec = { ...spec, approved_revision: reviewed.revision };
      if (plan) plan = { ...plan, approved_mode: body.mode };
      output = {
        build_id: "66666666-6666-4666-8666-666666666666",
        mission_id: id,
        specification_revision: reviewed.revision,
        status: "preparing",
        error_code: null,
        projects: body.projects.map((project: Record<string, string>) => ({
          project_id: project.project_id,
          base_branch: project.base_branch,
          base_commit: project.base_commit,
          branch: "sakti/m/" + id + "/" + project.project_id,
          path: null,
          status: "pending",
          error_code: null,
        })),
      };
      status = 202;
    } else if (method === "POST" && path === "/v1/agent-preferences/selections") {
      output = {
        ...prefs,
        revision: prefs.revision + 1,
        agents: [
          {
            agent_id: body.selection.configuration.agent_id,
            pinned: false,
            explicit_selections: 1,
          },
        ],
      };
    } else throw new Error("Unexpected fixture write");
    results.set(body.request_id, { key, value: output });
    if (lose) {
      lose = false;
      throw new Error("Lost response after commit");
    }
    return res(output, status);
  };
  return (
    <View class="min-h-0 flex-1 bg-background">
      <View class="min-h-0 flex-1">
        <If
          when={show()}
          else={<ActionButton label="Open Mission" onPress={() => show.set(true)} />}
        >
          <ActionButton label="Back to Missions" onPress={() => show.set(false)} />
          <SpecifyPanel
            missionId={id}
            readOnly={deny()}
            onOpenDocument={(next) => document.set(next)}
          />
          <If when={document()}>{(doc) => doc().render()}</If>
        </If>
      </View>
      <View class="shrink-0 flex-row flex-wrap gap-1 p-2">
        <ActionButton
          label="Fixture: kickoff approval"
          onPress={() => {
            permissionTurn = approval.mission.leader_attempt.attempt_id;
            chat = {
              ...chat,
              turns: [{ ...seed.turns[0], status: "running", assistant_text: "" }],
              default_selection: seed.turns[0].selection,
            };
          }}
        />
        <ActionButton
          label="Fixture: follow-up approval"
          onPress={() => {
            permissionTurn = stream.turn_id;
            place(stream);
          }}
        />
        <ActionButton label="Fixture: running" onPress={() => place(stream)} />
        <ActionButton label="Fixture: interrupt" onPress={() => place(crash)} />
        <ActionButton label="Fixture: fail" onPress={() => place(fail)} />
        <ActionButton label="Fixture: finish" onPress={() => place(done)} />
        <ActionButton
          label="Fixture: completed turn with Bash"
          onPress={() => {
            chat = {
              ...chat,
              turns: [
                {
                  ...seed.turns[0],
                  status: "interrupted",
                  error_code: "host_interrupted",
                },
              ],
            };
            place({
              ...done,
              assistant_text: "The latest turn staged the specification.",
              activity: {
                started_ms: 10,
                ended_ms: 20,
                truncated: false,
                calls: [
                  {
                    ordinal: 1,
                    name: "bash",
                    kind: "command",
                    path: "/workspace/wt-d69e240546235f0ef05c3865",
                    status: "completed",
                  },
                ],
              },
            });
          }}
        />
        <ActionButton
          label="Fixture: lose response"
          onPress={() => {
            lose = true;
          }}
        />
        <ActionButton
          label="Fixture: concurrent edit"
          onPress={() => {
            stale = true;
          }}
        />
        <ActionButton
          label="Fixture: invalid response"
          onPress={() => {
            bad = !bad;
          }}
        />
        <ActionButton label="Fixture: read-only" onPress={() => deny.set(true)} />
        <ActionButton label="Fixture: orchestration plan" onPress={() => seedPlan()} />
        <ActionButton
          label="Fixture: reviewed verification script"
          onPress={() => seedPlan(0, undefined, true)}
        />
        <ActionButton
          label="Fixture: blocked Max Parallel"
          onPress={() => seedPlan(0, "contract_freeze_check_unavailable")}
        />
        <ActionButton label="Fixture: stale plan" onPress={() => seedPlan(1)} />
        <ActionButton
          label="Fixture: pause reads"
          onPress={() => {
            hold = true;
          }}
        />
        <ActionButton
          label="Fixture: resume reads"
          onPress={() => {
            hold = false;
            release?.();
          }}
        />
        <Text>{"Writes: " + JSON.stringify(writes())}</Text>
      </View>
    </View>
  );
}
mount(FixtureApp);
