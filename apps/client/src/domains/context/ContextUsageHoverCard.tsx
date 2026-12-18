import { colorScheme, Image, Text, View, windowSize } from "nsh";
import { Button, HoverCard } from "nsh/base";
import theme from "~/theme.json";
import { ActionButton } from "~/shared/ui/plan-controls";
import type { useContextSnapshot } from "./useConversationContext";

const tokenCount = new Intl.NumberFormat(undefined, {
  notation: "compact",
  maximumFractionDigits: 1,
});

export function ContextUsageHoverCard(props: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onDetails: () => void;
  snapshot: ReturnType<typeof useContextSnapshot>;
}) {
  const usage = props.snapshot.usage;
  const fraction = () => Math.min(1, usage().ratio ?? 0);
  const tokenLabel = () => {
    const { used, limit } = usage();
    if (used === undefined) return "";
    return limit === undefined
      ? tokenCount.format(used) + " tokens"
      : tokenCount.format(used) + " / " + tokenCount.format(limit);
  };
  const status = () => {
    if (props.snapshot.loading() && !tokenLabel()) return "Loading context usage…";
    if (props.snapshot.error() && !tokenLabel()) return "Could not load context usage.";
    if (usage().used === undefined) return "Runtime hasn’t reported context usage.";
    if (usage().limit === undefined) return "Context limit wasn’t reported.";
    return "From the latest recorded turn.";
  };
  const ring = () => {
    const colors = theme.cssVars[colorScheme()];
    const circumference = 2 * Math.PI * 9;
    const filled = fraction() * circumference;
    const arc = filled
      ? `<circle cx="12" cy="12" r="9" stroke="${colors.foreground}"
          stroke-dasharray="${filled} ${circumference}" transform="rotate(-90 12 12)"/>`
      : "";
    const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke-width="2.5">
      <circle cx="12" cy="12" r="9" stroke="${colors.input}"/>
      ${arc}
    </svg>`;
    return "data:image/svg+xml," + encodeURIComponent(svg);
  };
  return (
    <HoverCard
      placement="top"
      align="end"
      offset={6}
      margin={12}
      openDelay={150}
      closeDelay={250}
      open={props.open}
      onOpenChange={({ open }) => props.onOpenChange(open)}
      popupClass="rounded-lg border border-workspace-outline bg-popover"
      popupStyle={{ width: Math.min(292, windowSize().width - 24) }}
      trigger={
        <Button
          accessibilityLabel="Context usage"
          accessibilityState={{ hasPopup: true }}
          expanded={props.open}
          onPress={() => props.onOpenChange(true)}
          class="size-8 shrink-0 items-center justify-center rounded-md hover:bg-muted aria-expanded:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
        >
          <Image
            accessible={false}
            src={ring()}
            fadeDuration={0}
            style={{ width: 20, height: 20 }}
          />
        </Button>
      }
    >
      <View class="gap-3 px-4 py-3">
        <View class="flex-row items-center justify-between gap-2">
          <Text class="text-sm font-semibold text-foreground">Context window</Text>
          <Text class="text-xs text-muted-foreground">{tokenLabel()}</Text>
        </View>
        <If when={usage().ratio !== undefined}>
          <View
            role="progressbar"
            accessibilityLabel="Context window used"
            accessibilityValue={{ min: 0, max: 100, now: Math.round(fraction() * 100) }}
            class="h-1.5 overflow-hidden rounded-full bg-input"
          >
            <View
              class="h-full rounded-full bg-foreground"
              style={{ width: `${fraction() * 100}%` }}
            />
          </View>
        </If>
        <Text class="text-xs text-muted-foreground" accessibilityLiveRegion="polite">
          {status()}
        </Text>
        <View class="items-end">
          <ActionButton
            label="View details"
            variant="secondary"
            size="compact"
            onPress={props.onDetails}
          />
        </View>
      </View>
    </HoverCard>
  );
}
