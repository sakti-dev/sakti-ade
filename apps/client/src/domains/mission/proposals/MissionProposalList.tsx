import { cleanup, signal, Text, View, type JSX } from "nsh";
import { ActionButton } from "~/shared/ui/plan-controls";
import { listProposals, ServiceError } from "../api";
import type { Proposal } from "../wire";
import { MissionProposalCard } from "./MissionProposalCard";

const printable = (error: unknown) =>
  error instanceof ServiceError ? error.code : "Invalid or unavailable Host response";
type Props = { originRequestId: string; onOpenMission(id: string): void };
function OriginList(props: Props) {
  const origin = props.originRequestId,
    scope = new AbortController(),
    rows = signal<Proposal[]>([]),
    next = signal<string | null>(null);
  const busy = signal(false),
    notice = signal(""),
    seen = new Set<string>();
  let timer: ReturnType<typeof setTimeout> | undefined;
  let emptyPolls = 0;
  cleanup(() => {
    scope.abort();
    if (timer !== undefined) clearTimeout(timer);
  });
  async function load() {
    if (busy() || scope.signal.aborted) return;
    busy.set(true);
    notice.set("");
    try {
      const page = await listProposals(origin, scope.signal, next() ?? undefined);
      if (scope.signal.aborted) return;
      if (
        (page.next && seen.has(page.next)) ||
        page.rows.some((p) => rows().some((r) => r.proposal_id === p.proposal_id))
      )
        throw new Error();
      if (page.next) seen.add(page.next);
      rows.set([...rows(), ...page.rows]);
      next.set(page.next);
      if (!rows().length) notice.set("No Mission proposal yet.");
    } catch (e) {
      if (!scope.signal.aborted) notice.set(printable(e));
    } finally {
      if (!scope.signal.aborted) {
        busy.set(false);
        // Proposal preparation is asynchronous after the Plan reply completes.
        if (!rows().length && notice() === "No Mission proposal yet." && emptyPolls++ < 360) {
          timer = setTimeout(() => {
            timer = undefined;
            void load();
          }, 500);
        }
      }
    }
  }
  void load();
  return (
    <View class="gap-2">
      <Each of={rows()} key={(p) => p.proposal_id}>
        {(p) => <MissionProposalCard initial={p()} onOpenMission={props.onOpenMission} />}
      </Each>
      <If when={!!notice()}>
        <Text class="text-sm text-muted-foreground">{notice()}</Text>
      </If>
      <If when={!rows().length || next() !== null}>
        <ActionButton
          label={rows().length ? "More proposals" : "Check for proposals"}
          disabled={busy()}
          onPress={() => void load()}
        />
      </If>
    </View>
  );
}
export function MissionProposalList(props: Props): JSX.Element {
  // Identity changes dispose the entire old request tree, even in a recycled Plan row.
  return (
    <Each of={[props.originRequestId]} key={(id) => id}>
      {(id) => <OriginList originRequestId={id()} onOpenMission={props.onOpenMission} />}
    </Each>
  );
}
