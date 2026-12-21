import { mount, signal, View } from "nsh";
import { Window, isAvailable as desktopWindows } from "nsh/desktop";
import { ActionButton } from "~/shared/ui/plan-controls";
import { ChatWindow } from "../components/ChatWindow";
import { ChatTurn } from "../components/ChatTurn";
import type { StreamFrame } from "../stream-wire";

type Event = StreamFrame["event"];
const start = Date.now() - 8000;
const script = {
  script_id: "research",
  label: "Trace sign-in validation",
  status: "completed",
  code: 'await tools.read({ path: "src/auth/google.ts" });',
};
const run = {
  id: "explore",
  preset: "explore",
  title: "Check the API verifier",
  task: "Trace token checks",
  reply: "Both clients use the same verifier.",
  status: "completed" as const,
};
const research: Event[] = [
  { type: "turn_started" },
  { type: "text_delta", delta: "I’ll check how the clients validate sign-in." },
  { type: "thinking_delta", delta: "Check whether both clients reach the same verifier." },
  { type: "script_updated", script },
  {
    type: "tool_started",
    tool: { ordinal: 1, name: "search", kind: "search", status: "completed", path: null },
  },
  ...["src/auth/google.ts", "src/routes/auth.ts", "src/client.ts"].map((path, index): Event => ({
    type: "tool_started",
    tool: { ordinal: index + 2, name: "read", kind: "read", status: "completed", path },
  })),
  { type: "subagent_updated", run },
  {
    type: "subagent_updated",
    run: { ...run, id: "loopback", title: "Compare loopback callbacks" },
  },
  {
    type: "text_delta",
    delta: "Both clients use the same verifier. I’ll update it and run the tests.",
  },
];
const command = {
  ordinal: 5,
  kind: "command",
  name: "bash",
  path: null,
  status: "running",
} as const;
const waiting: Event[] = [
  ...research,
  { type: "tool_started", tool: command },
  {
    type: "approval_pending",
    ordinal: 5,
    approval: {
      approval_id: "preview",
      title: "Allow bash?",
      summary: "Run the OAuth tests.",
      tool_name: "bash",
      command: "cargo test oauth_loopback",
      can_approve_for_session: true,
      can_switch_mode: false,
      status: "pending",
    },
  },
];
const completed: Event[] = [
  ...research,
  { type: "tool_started", tool: command },
  { type: "tool_dispatched", ordinal: 5 },
  { type: "tool_finished", tool: { ...command, status: "completed" } },
  {
    type: "text_delta",
    delta: "Both clients now accept the configured audience. All four tests passed.",
  },
  { type: "turn_finished", status: "completed" },
];

function TimelinePreview() {
  const state = signal<"running" | "waiting" | "patch" | "completed" | "approved" | "denied">(
    "running",
  );
  const selectedRun = signal("");
  const approvalStatus = signal("approved");
  const http = globalThis.fetch;
  globalThis.fetch = async (input, init) => {
    if (String(input).endsWith("/v1/codemode/approvals/preview") && init?.method === "POST") {
      const decision = typeof init.body === "string" ? JSON.parse(init.body).decision : null;
      const status =
        decision === "approve_for_session"
          ? "approved_for_session"
          : decision === "approve_once"
            ? "approved"
            : "denied";
      approvalStatus.set(status);
      state.set(status === "denied" ? "denied" : "approved");
      return new Response(
        JSON.stringify({
          approval_id: "preview",
          status,
        }),
      );
    }
    return http(input, init);
  };
  const settled = () => ["completed", "approved", "denied"].includes(state());
  const events = (): Event[] => {
    switch (state()) {
      case "waiting":
        return waiting;
      case "patch":
        return [
          {
            type: "approval_pending",
            approval: {
              approval_id: "patch",
              title: "Allow apply_patch?",
              summary: "Apply multi-file patch",
              path: "src/config.ts (+1 more)",
              diff_preview: "-const retries = 2;\n+const retries = 3;",
              can_switch_mode: false,
              status: "pending",
            },
          },
        ];
      case "completed":
        return completed;
      case "approved":
        return [
          ...waiting,
          { type: "approval_resolved", approval_id: "preview", status: approvalStatus() },
          ...completed.slice(research.length + 1),
        ];
      case "denied":
        return [
          ...waiting,
          { type: "approval_resolved", approval_id: "preview", status: "denied" },
          { type: "text_delta", delta: "The test command was denied." },
          { type: "turn_finished", status: "completed" },
        ];
      default:
        return research;
    }
  };
  const turn = () => ({
    id: "preview",
    author: "Leader",
    userText: "Allow desktop sign-in and verify the result.",
    reply: "",
    status: settled() ? ("completed" as const) : ("running" as const),
    stream: events().map((event, index): StreamFrame => ({
      seq: index + 1,
      ts_ms: start + index * 1000,
      scope: "specify",
      id: "preview",
      turn_id: "preview",
      event,
    })),
  });
  return (
    <View class="min-h-0 flex-1 gap-2 bg-background p-3">
      <View class="flex-row gap-2">
        <ActionButton label="Running" onPress={() => state.set("running")} />
        <ActionButton label="Waiting for approval" onPress={() => state.set("waiting")} />
        <ActionButton label="Patch approval" onPress={() => state.set("patch")} />
        <ActionButton label="Finish demo turn" onPress={() => state.set("completed")} />
        <If when={selectedRun()}>
          <ActionButton label={"Open tab " + selectedRun()} onPress={() => selectedRun.set("")} />
        </If>
      </View>
      <ChatWindow
        turns={[turn()]}
        keyOf={(item) => item.id}
        transcriptId="timeline-preview"
        composerId="timeline-preview-composer"
        label="Timeline preview"
        showComposer={false}
        renderTurn={(item) => (
          <ChatTurn turn={item()} onOpenExplore={(child) => selectedRun.set(child.title)} />
        )}
      />
    </View>
  );
}

mount(() => (desktopWindows ? <Window id="main">{TimelinePreview}</Window> : <TimelinePreview />));
