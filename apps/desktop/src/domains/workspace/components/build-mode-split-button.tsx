import type { BuildExecutionMode } from "@sakti-code/server";
import {
  Menu,
  MenuContent,
  MenuItemIndicator,
  MenuRadioGroup,
  MenuRadioItem,
  MenuTrigger,
} from "@ui-sdk/solid/menu";
import { FiCheck, FiChevronDown, FiPlay } from "solid-icons/fi";
import { createSignal, For } from "solid-js";

import { cn } from "~/shared/lib/cn";

import { approveMissionBuild, isMissionActionPending } from "../stores/workspace-store";

interface BuildModeOption {
  readonly value: BuildExecutionMode;
  readonly label: string;
  readonly shortLabel: string;
  readonly description: string;
  readonly disabled?: boolean;
  readonly badge?: string;
}

const BUILD_MODE_OPTIONS: readonly BuildModeOption[] = [
  {
    description: "Runs in a single worktree",
    label: "1 Worker · Sequential",
    shortLabel: "Approve & Build",
    value: "seq",
  },
  {
    badge: "Phase 2",
    description: "Unblocks dependency waves automatically",
    disabled: true,
    label: "Parallel · Wait for Unblocked",
    shortLabel: "Parallel · DAG",
    value: "dag",
  },
  {
    badge: "Phase 2",
    description: "Parallel slice workers after contract freeze",
    disabled: true,
    label: "Max Parallel · Contract-First",
    shortLabel: "Max Parallel",
    value: "max",
  },
];

export interface BuildModeSplitButtonProps {
  readonly missionId: string;
  readonly initialMode?: BuildExecutionMode | undefined;
}

export const BuildModeSplitButton = (props: BuildModeSplitButtonProps) => {
  const [selectedMode, setSelectedMode] = createSignal<BuildExecutionMode>(
    props.initialMode === "seq" ? "seq" : "seq",
  );
  const busy = () => isMissionActionPending(props.missionId);
  const activeOption = () =>
    BUILD_MODE_OPTIONS.find((option) => option.value === selectedMode()) ?? BUILD_MODE_OPTIONS[0];

  return (
    <div class="inline-flex items-stretch">
      <button
        class={cn(
          "border-primary bg-primary hover:not-disabled:bg-primary/90 inline-flex cursor-pointer items-center gap-1.5 rounded-l-md border px-2.5 py-1 text-xs font-medium text-white transition-colors disabled:cursor-not-allowed disabled:opacity-60",
        )}
        disabled={busy()}
        onClick={() => void approveMissionBuild(props.missionId, selectedMode())}
        type="button"
      >
        <FiPlay aria-hidden="true" size={12} />
        <span>{activeOption().shortLabel}</span>
        <kbd class="ml-0.5 rounded bg-white/15 px-1 py-0.5 font-mono text-[10px] leading-none text-white/90">
          ⌘↵
        </kbd>
      </button>
      <Menu>
        <MenuTrigger
          aria-label="Choose build execution mode"
          class={cn(
            "border-primary bg-primary hover:not-disabled:bg-primary/90 inline-flex cursor-pointer items-center justify-center rounded-r-md border border-l border-l-white/20 px-1.5 text-white transition-colors disabled:cursor-not-allowed disabled:opacity-60",
          )}
          disabled={busy()}
        >
          <FiChevronDown aria-hidden="true" size={12} />
        </MenuTrigger>
        <MenuContent
          align="end"
          class="border-border bg-popover text-popover-foreground z-40 min-w-64 rounded-md border p-1 shadow-lg outline-none"
          side="bottom"
          sideOffset={6}
        >
          <MenuRadioGroup
            name="build-execution-mode"
            onValueChange={(value) => {
              if (value === "seq") {
                setSelectedMode("seq");
              }
            }}
            value={selectedMode()}
          >
            <For each={BUILD_MODE_OPTIONS}>
              {(option) => (
                <MenuRadioItem
                  class={cn(
                    "data-highlighted:bg-accent flex w-full cursor-pointer items-start gap-2 rounded px-2 py-1.5 text-left text-xs transition-colors outline-none",
                    option.disabled && "cursor-not-allowed opacity-55",
                  )}
                  disabled={option.disabled}
                  value={option.value}
                >
                  <MenuItemIndicator class="text-primary mt-0.5 inline-flex w-3.5 shrink-0 items-center justify-center">
                    <FiCheck aria-hidden="true" size={12} />
                  </MenuItemIndicator>
                  <div class="min-w-0 flex-1">
                    <div class="flex items-center justify-between gap-2">
                      <span class="text-foreground font-medium">{option.label}</span>
                      {option.badge ? (
                        <span class="border-border bg-secondary text-muted-foreground rounded border px-1.5 py-0.5 text-[10px] leading-none font-medium">
                          {option.badge}
                        </span>
                      ) : null}
                    </div>
                    <p class="text-muted-foreground mt-0.5 text-[11px]">{option.description}</p>
                  </div>
                </MenuRadioItem>
              )}
            </For>
          </MenuRadioGroup>
        </MenuContent>
      </Menu>
    </div>
  );
};
