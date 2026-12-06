import { For } from "solid-js";

import { cn } from "~/shared/lib/cn";

export interface SegmentedOption<T extends string> {
  readonly value: T;
  readonly label: string;
}

/**
 * Compact segmented control (the prototype's pill switch) used by the Files
 * inspector and File/Diff tab toggles.
 */
export const Segmented = <T extends string>(props: {
  readonly label: string;
  readonly options: readonly SegmentedOption<T>[];
  readonly value: T;
  readonly onChange: (value: T) => void;
  readonly class?: string;
}) => (
  <div
    aria-label={props.label}
    class={cn(
      "border-border bg-card flex gap-0.5 rounded-md border p-0.5",
      props.class
    )}
    role="group"
  >
    <For each={props.options}>
      {(option) => {
        const isActive = () => props.value === option.value;
        return (
          <button
            aria-pressed={isActive() ? "true" : "false"}
            class={cn(
              "flex-1 cursor-pointer rounded px-2 py-0.5 text-[11px] font-medium transition-colors",
              isActive()
                ? "bg-secondary text-foreground"
                : "text-muted-foreground hover:text-foreground"
            )}
            onClick={() => props.onChange(option.value)}
            type="button"
          >
            {option.label}
          </button>
        );
      }}
    </For>
  </div>
);
