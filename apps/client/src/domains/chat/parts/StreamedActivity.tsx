import { cleanup, computed, effect, Scroll, signal, Text, View, type ViewRef } from "nsh";
import type { ExploreRun } from "~/contracts/chat";
import { ActionButton } from "~/shared/ui/plan-controls";
import { hostOrigin } from "~/shared/host/host-connection";
import { ChatMarkdown } from "../components/ChatMarkdown";
import { TransitionCard } from "../components/TransitionCard";
import type { Approval, StreamFrame } from "../stream-wire";
import { projectTimeline, summarizeWork, type TimelineRow } from "../timeline";
import { formatToolOutput } from "../tool-output";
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
function ActivityPayload(props: { label: string; text: string; truncated?: boolean }) {
  return (
    <Scroll accessibilityLabel={props.label} class="min-w-0 w-full" style={{ maxHeight: 300 }}>
      <If when={props.text}>
        <Detail text={props.text} testID={props.label + " content"} />
      </If>
      <If when={props.truncated}>
        <Text class="px-2 py-1 text-xs text-muted-foreground">Output truncated</Text>
      </If>
    </Scroll>
  );
}

function permissionStatus(status?: string) {
  switch (status) {
    case "pending":
      return { label: "Awaiting approval", icon: "◇", color: "text-warning" };
    case "approved_for_session":
      return { label: "Approved for session", icon: "✓", color: "text-connected" };
    case "approved":
    case "mode_switched":
      return { label: "Approved", icon: "✓", color: "text-connected" };
    case "denied":
      return { label: "Denied", icon: "×", color: "text-destructive" };
    case "interrupted":
      return { label: "Request ended", icon: "–", color: "text-muted-foreground" };
  }
}

function PermissionCard(props: {
  approval: Approval;
  onResolved: (id: string, status: string) => void;
}) {
  const busy = signal(false);
  const issue = signal("");
  const confirmSwitch = signal(false);

  async function decide(decision: "approve_once" | "approve_for_session" | "deny" | "switch_mode") {
    if (busy()) return;
    const id = props.approval.approval_id;
    busy.set(true);
    issue.set("");
    try {
      const result = await fetch(hostOrigin + "/v1/codemode/approvals/" + encodeURIComponent(id), {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(
          decision === "switch_mode" ? { decision, mode: "full_access" } : { decision },
        ),
      });
      if (!result.ok) {
        if ([404, 409, 410].includes(result.status)) {
          issue.set(
            "The Host could not confirm this decision. Waiting for the latest request status.",
          );
          return;
        }
        throw new Error("Decision unavailable");
      }
      const receipt = await result.json();
      if (
        receipt.approval_id !== id ||
        !["approved", "approved_for_session", "denied", "interrupted", "mode_switched"].includes(
          receipt.status,
        )
      )
        throw new Error("Unconfirmed decision");
      props.onResolved(id, receipt.status);
    } catch {
      issue.set("Could not confirm the permission decision.");
    } finally {
      busy.set(false);
    }
  }

  return (
    <TransitionCard
      title="Permission requested"
      icon={<ActivityIcon name="permission" />}
      description={props.approval.summary}
      actions={
        <>
          <ActionButton
            label="Deny"
            variant="danger"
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
          <If when={props.approval.can_approve_for_session}>
            <ActionButton
              label="Allow for this session"
              variant="secondary"
              disabled={busy()}
              onPress={() => void decide("approve_for_session")}
            />
          </If>
          <ActionButton
            label="Approve once"
            disabled={busy()}
            onPress={() => void decide("approve_once")}
          />
        </>
      }
    >
      <If when={props.approval.command || props.approval.path}>
        {(target) => <Detail text={target()} />}
      </If>
      <If when={props.approval.diff_preview}>{(preview) => <Detail text={preview()} />}</If>
      <If when={props.approval.can_approve_for_session}>
        <Text class="text-xs text-muted-foreground">
          {"Session approval applies to this command in " +
            (props.approval.cwd && props.approval.cwd !== "."
              ? props.approval.cwd
              : "the project root") +
            "."}
        </Text>
      </If>
      <If when={issue()}>
        {(message) => <Text class="text-xs text-destructive">{message()}</Text>}
      </If>
    </TransitionCard>
  );
}

function TimelineItem(props: {
  row: TimelineRow;
  streaming: boolean;
  onResolved: (id: string, status: string, ordinal?: number) => void;
  onToolAnchor: (ordinal: number, anchor: ViewRef) => void;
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
            reveal={item().parts.some((part) => part.kind === "tool" && !!part.permission)}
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
                      const permission = () => {
                        const current = value();
                        return current.kind === "tool"
                          ? (current.permission?.status ??
                              (current.sessionApproved ? "approved_for_session" : undefined))
                          : undefined;
                      };
                      const command = () => {
                        const current = value();
                        return current.kind === "tool" ? current.permission?.command : undefined;
                      };
                      const dispatched = () => {
                        const current = value();
                        return (
                          current.kind === "tool" &&
                          ((!current.permission && !current.sessionApproved) || current.dispatched)
                        );
                      };
                      const failed = () =>
                        tool()?.status === "failed" || tool()?.status === "interrupted";
                      const output = computed(() => {
                        const receipt = tool();
                        const request = command();
                        return (
                          (receipt && formatToolOutput(receipt)) ??
                          (request ? { text: request, truncated: false } : undefined)
                        );
                      });
                      return (
                        <ActivityDisclosure
                          label={[
                            tool()?.name ?? tool()?.kind,
                            command() ??
                              tool()?.path ??
                              (tool()?.target_summary === tool()?.name
                                ? undefined
                                : tool()?.target_summary),
                          ]
                            .filter(Boolean)
                            .join(" · ")}
                          onAnchor={(anchor) => {
                            const receipt = tool();
                            if (receipt) props.onToolAnchor(receipt.ordinal, anchor);
                          }}
                          permission={permissionStatus(permission())}
                          trailing={
                            !dispatched()
                              ? undefined
                              : tool()?.status === "running"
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
                            {(preview) => (
                              <ActivityPayload
                                label="Tool output"
                                text={preview().text}
                                truncated={preview().truncated}
                              />
                            )}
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
        {(item) => (
          <If
            when={item().approval.status === "pending"}
            else={
              <ActivityDisclosure
                label={item().approval.tool_name ?? item().approval.title}
                permission={permissionStatus(item().approval.status)}
                icon={<ActivityIcon name={item().approval.tool_name ?? "permission"} />}
              >
                <Detail
                  text={item().approval.command ?? item().approval.path ?? item().approval.summary}
                />
              </ActivityDisclosure>
            }
          >
            <PermissionCard
              approval={item().approval}
              onResolved={(id, status) => props.onResolved(id, status, item().ordinal)}
            />
          </If>
        )}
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
  const toolAnchors = new Map<number, ViewRef>();
  const decisions = signal<ReadonlyMap<string, string>>(new Map());
  const timeline = computed(() => projectTimeline(props.frames, running(), decisions()));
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
          onToolAnchor={(ordinal, anchor) => toolAnchors.set(ordinal, anchor)}
          onResolved={(id, status, ordinal) => {
            decisions.update((receipts) => new Map(receipts).set(id, status));
            if (ordinal !== undefined) queueMicrotask(() => toolAnchors.get(ordinal)?.focus());
          }}
          streaming={props.running && timeline().rows.at(-1)?.id === row().id}
          onOpenExplore={props.onOpenExplore}
        />
      )}
    </Each>
  );
  const reply = () => timeline().final ?? (timeline().hasText ? "" : props.reply);
  const status = () => {
    const { retry, indexing, pausedAt } = timeline();
    if (retry) {
      const owner = retry.owner === "host" ? "Retrying launch" : "Provider retry";
      const count = retry.limit === null ? retry.attempt : retry.attempt + "/" + retry.limit;
      const delay = retry.delay_ms === null ? "" : " in " + Math.ceil(retry.delay_ms / 1000) + "s";
      return owner + " " + count + delay;
    }
    if (indexing) return "Indexing project…";
    const workingTime = duration();
    if (pausedAt) return "Paused for approval" + (workingTime ? " · " + workingTime : "");
    return workingTime ? "Working for " + workingTime + "…" : "Working…";
  };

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
          <Text class="border-b border-border pb-2 text-xs text-muted-foreground">{status()}</Text>
          {body()}
        </View>
      </If>
      <If when={reply()}>
        {(text) => <ChatMarkdown markdown={text()} streaming={props.running} />}
      </If>
    </View>
  );
}
