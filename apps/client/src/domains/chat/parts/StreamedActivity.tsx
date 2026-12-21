import { cleanup, computed, effect, Scroll, signal, Text, View } from "nsh";
import type { ExploreRun } from "~/contracts/chat";
import { ActionButton } from "~/shared/ui/plan-controls";
import { hostOrigin } from "~/shared/host/host-connection";
import { ChatMarkdown } from "../components/ChatMarkdown";
import { TransitionCard } from "../components/TransitionCard";
import type { Approval, StreamFrame } from "../stream-wire";
import { projectTimeline, summarizeWork, type TimelineRow } from "../timeline";
import { ActivityDisclosure } from "./ActivityDisclosure";
import { ActivityIcon } from "./ActivityIcon";
import { ExploreRunRow } from "./ExploreRunRow";

function elapsed(start: number, end: number) {
  const seconds = Math.max(0, Math.floor((end - start) / 1000));
  if (seconds < 1) return "<1s";
  const hours = Math.floor(seconds / 3600);
  const minutes = Math.floor(seconds / 60) % 60;
  return [hours && hours + "h", minutes && minutes + "m", seconds % 60 && (seconds % 60) + "s"]
    .filter(Boolean)
    .join(" ");
}

function Detail(props: { text: string; testID?: string }) {
  return (
    <View testID={props.testID} selectable class="min-w-0 rounded-md bg-dock p-2">
      <Text class="font-mono text-xs text-foreground">{props.text}</Text>
    </View>
  );
}

// Only script and tool payloads get their own scroll area, not approvals or the work group.
function ActivityPayload(props: { label: string; text: string }) {
  return (
    <Scroll accessibilityLabel={props.label} class="min-w-0 w-full" style={{ maxHeight: 300 }}>
      <Detail text={props.text} testID={props.label + " content"} />
    </Scroll>
  );
}

function PermissionCard(props: { approval: Approval; running: boolean }) {
  const busy = signal(false);
  const response = signal("");
  const issue = signal("");
  const confirmSwitch = signal(false);
  const pending = () => props.running && props.approval.status === "pending" && !response();
  async function decide(decision: "approve_once" | "deny" | "switch_mode") {
    if (!pending() || busy()) return;
    busy.set(true);
    issue.set("");
    try {
      const result = await fetch(
        hostOrigin + "/v1/codemode/approvals/" + encodeURIComponent(props.approval.approval_id),
        {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify(
            decision === "switch_mode" ? { decision, mode: "full_access" } : { decision },
          ),
        },
      );
      if (!result.ok) {
        if (result.status === 404 || result.status === 409 || result.status === 410) {
          response.set("Permission request is no longer active");
          return;
        }
        throw new Error("Decision unavailable");
      }
      const receipt = await result.json();
      if (
        receipt.approval_id !== props.approval.approval_id ||
        !["approved", "denied", "interrupted", "mode_switched"].includes(receipt.status)
      )
        throw new Error("Unconfirmed decision");
      response.set(receipt.status);
    } catch {
      issue.set("Could not confirm the permission decision.");
    } finally {
      busy.set(false);
    }
  }
  const label = () => {
    if (pending()) return "Permission requested";
    const status = response() || props.approval.status;
    if (status === "approved" || status === "mode_switched") return "Permission granted";
    if (status === "denied") return "Permission denied";
    return "Permission request ended";
  };
  return (
    <TransitionCard
      title={label()}
      icon={<ActivityIcon name="permission" failed={label() === "Permission denied"} />}
      description={props.approval.summary}
      actions={
        pending() ? (
          <>
            <ActionButton
              label="Deny"
              variant="secondary"
              disabled={busy()}
              onPress={() => void decide("deny")}
            />
            <If when={props.approval.can_switch_mode}>
              <ActionButton
                label={confirmSwitch() ? "Confirm Full access" : "Switch to Full access"}
                variant="secondary"
                disabled={busy()}
                onPress={() =>
                  confirmSwitch() ? void decide("switch_mode") : confirmSwitch.set(true)
                }
              />
            </If>
            <ActionButton
              label="Approve once"
              disabled={busy()}
              onPress={() => void decide("approve_once")}
            />
          </>
        ) : undefined
      }
    >
      <If when={props.approval.command || props.approval.path}>
        {(target) => <Detail text={target()} />}
      </If>
      <If when={props.approval.diff_preview}>{(preview) => <Detail text={preview()} />}</If>
      <If when={issue()}>
        {(message) => <Text class="text-xs text-destructive">{message()}</Text>}
      </If>
    </TransitionCard>
  );
}

function TimelineItem(props: {
  row: TimelineRow;
  streaming: boolean;
  running: boolean;
  onOpenExplore?: (run: ExploreRun) => void;
}) {
  const row = () => props.row;
  return (
    <>
      <If when={row().kind === "text" ? (row() as ExtractText) : undefined}>
        {(item) => <ChatMarkdown markdown={item().markdown} streaming={props.streaming} />}
      </If>
      <If when={row().kind === "thought" ? (row() as ExtractText) : undefined}>
        {(item) => (
          <ActivityDisclosure
            label="Thought"
            collapsedLabel={item().markdown.replace(/\s+/g, " ")}
            icon={<ActivityIcon name="thought" />}
          >
            <ChatMarkdown markdown={item().markdown} streaming={props.streaming} />
          </ActivityDisclosure>
        )}
      </If>
      <If
        when={row().kind === "work" ? (row() as Extract<TimelineRow, { kind: "work" }>) : undefined}
      >
        {(item) => (
          <ActivityDisclosure
            label={summarizeWork(item().parts)}
            icon={<ActivityIcon name="work" />}
            inline
          >
            <Each of={item().parts} key={(part) => part.id}>
              {(part) => (
                <>
                  <If when={part().kind === "script" ? part() : undefined}>
                    {(value) => {
                      const script = () => {
                        const current = value();
                        return current.kind === "script" ? current.script : undefined;
                      };
                      const failure = () => {
                        const status = script()?.status;
                        if (status === "interrupted" || status === "aborted") return "interrupted";
                        if (status && status !== "running" && status !== "completed")
                          return "failed";
                      };
                      return (
                        <ActivityDisclosure
                          label={script()?.label ? "codemode · " + script()?.label : "codemode"}
                          icon={<ActivityIcon name="sakti_codemode" failed={!!failure()} />}
                          failure={failure()}
                        >
                          <If when={script()?.code}>
                            {(code) => <ActivityPayload label="Code Mode source" text={code()} />}
                          </If>
                        </ActivityDisclosure>
                      );
                    }}
                  </If>
                  <If when={part().kind === "tool" ? part() : undefined}>
                    {(value) => {
                      const tool = () => {
                        const current = value();
                        return current.kind === "tool" ? current.tool : undefined;
                      };
                      const failed = () =>
                        tool()?.status === "failed" || tool()?.status === "interrupted";
                      const output = () => {
                        const receipt = tool();
                        // Earlier Hosts used bare Completed for a success with no captured output.
                        // A serialized JSON string (including its quotes) is real data.
                        if (receipt?.status === "completed" && receipt.detail_preview === "Completed")
                          return undefined;
                        return receipt?.detail_preview;
                      };
                      return (
                        <ActivityDisclosure
                          label={[
                            tool()?.name ?? tool()?.kind,
                            tool()?.path ??
                              (tool()?.target_summary === tool()?.name
                                ? undefined
                                : tool()?.target_summary),
                          ]
                            .filter(Boolean)
                            .join(" · ")}
                          trailing={
                            tool()?.status === "running"
                              ? "Running"
                              : tool()?.duration_ms === undefined
                                ? undefined
                                : tool()?.duration_ms + "ms"
                          }
                          failure={failed() ? "failed" : undefined}
                          icon={
                            <ActivityIcon
                              name={tool()?.name}
                              kind={tool()?.kind}
                              failed={failed()}
                            />
                          }
                        >
                          <If when={output()}>
                            {(preview) => <ActivityPayload label="Tool output" text={preview()} />}
                          </If>
                        </ActivityDisclosure>
                      );
                    }}
                  </If>
                </>
              )}
            </Each>
          </ActivityDisclosure>
        )}
      </If>
      <If
        when={
          row().kind === "subagents"
            ? (row() as Extract<TimelineRow, { kind: "subagents" }>)
            : undefined
        }
      >
        {(item) => (
          <ActivityDisclosure
            label={item().runs.length + (item().runs.length === 1 ? " subagent" : " subagents")}
            trailing={item().runs.filter((run) => run.status === "completed").length + " done"}
            icon={<ActivityIcon name="subagent" />}
            inline
          >
            <Each of={item().runs} key={(run) => run.id}>
              {(run) => (
                <If when={props.onOpenExplore} else={<Text class="text-xs">{run().title}</Text>}>
                  <ExploreRunRow run={run()} onOpen={(value) => props.onOpenExplore?.(value)} />
                </If>
              )}
            </Each>
          </ActivityDisclosure>
        )}
      </If>
      <If
        when={
          row().kind === "approval"
            ? (row() as Extract<TimelineRow, { kind: "approval" }>)
            : undefined
        }
      >
        {(item) => <PermissionCard approval={item().approval} running={props.running} />}
      </If>
    </>
  );
}

type ExtractText = Extract<TimelineRow, { markdown: string }>;

export function StreamedActivity(props: {
  frames: readonly StreamFrame[];
  running: boolean;
  reply: string;
  onOpenExplore?: (run: ExploreRun) => void;
}) {
  const running = computed(() => props.running);
  const timeline = computed(() => projectTimeline(props.frames, running()));
  const now = signal(Date.now());
  effect(() => {
    // Status polling can replace the turn while it is still running.
    if (!running()) return;
    now.set(Date.now());
    const timer = setInterval(() => now.set(Date.now()), 1000);
    cleanup(() => clearInterval(timer));
  });
  const duration = () => {
    const { started, ended, pausedAt } = timeline();
    return started === undefined || (!props.running && ended === undefined)
      ? ""
      : elapsed(started, props.running ? (pausedAt ?? now()) : ended!);
  };
  const body = () => (
    <Each of={timeline().rows} key={(row) => row.id}>
      {(row) => (
        <TimelineItem
          row={row()}
          running={props.running && timeline().ended === undefined}
          streaming={props.running && timeline().rows.at(-1)?.id === row().id}
          onOpenExplore={props.onOpenExplore}
        />
      )}
    </Each>
  );
  const reply = () => timeline().final ?? (timeline().hasText ? "" : props.reply);

  return (
    <View class="gap-2">
      <If
        when={props.running}
        else={
          <If when={timeline().rows.length > 0}>
            <ActivityDisclosure
              label={duration() ? "Worked for " + duration() : "Activity"}
              summary={{
                timestamp: timeline().ended
                  ? new Date(timeline().ended!).toLocaleTimeString([], {
                      hour: "numeric",
                      minute: "2-digit",
                    })
                  : undefined,
              }}
              inline
            >
              {body()}
            </ActivityDisclosure>
          </If>
        }
      >
        <View class="gap-2">
          <Text class="border-b border-border pb-2 text-xs text-muted-foreground">
            {timeline().indexing
              ? "Indexing project…"
              : timeline().pausedAt
                ? "Paused for approval" + (duration() ? " · " + duration() : "")
                : duration()
                  ? "Working for " + duration() + "…"
                  : "Working…"}
          </Text>
          {body()}
        </View>
      </If>
      <If when={reply()}>
        {(text) => <ChatMarkdown markdown={text()} streaming={props.running} />}
      </If>
    </View>
  );
}
