import {
  Menu,
  MenuContent,
  MenuItemIndicator,
  MenuRadioGroup,
  MenuRadioItem,
  MenuTrigger,
} from "@ui-sdk/solid";
import { FiCheck, FiChevronDown } from "solid-icons/fi";
import type { Component } from "solid-js";
import { createEffect, createMemo, createSignal, For, Show } from "solid-js";

import { fetchWorkspaceBranches } from "~/shared/lib/server-api";

export interface BranchSelectProps {
  readonly disabled?: boolean;
  readonly onChange: (branch: string) => void;
  readonly value: string;
  readonly workspaceId: string;
}

export const BranchSelect: Component<BranchSelectProps> = (props) => {
  const [branches, setBranches] = createSignal<readonly string[]>([]);
  const [loading, setLoading] = createSignal(false);
  let requestGeneration = 0;

  createEffect(
    () => props.workspaceId,
    () => {
      requestGeneration += 1;
      setBranches([]);
      setLoading(false);
    },
  );

  const loadBranches = async (): Promise<void> => {
    const workspaceId = props.workspaceId;
    if (workspaceId.length === 0) {
      return;
    }
    const generation = ++requestGeneration;
    setLoading(true);
    try {
      const result = await fetchWorkspaceBranches(workspaceId);
      if (generation !== requestGeneration) {
        return;
      }
      if (result !== null) {
        setBranches(result.branches);
      }
    } finally {
      if (generation === requestGeneration) {
        setLoading(false);
      }
    }
  };

  const options = createMemo<readonly string[]>(() => {
    const seen = new Set<string>();
    const ordered: string[] = [];
    if (props.value.length > 0 && !branches().includes(props.value)) {
      seen.add(props.value);
      ordered.push(props.value);
    }
    for (const branch of branches()) {
      if (branch.length === 0 || seen.has(branch)) {
        continue;
      }
      seen.add(branch);
      ordered.push(branch);
    }
    if (props.value.length > 0 && !seen.has(props.value)) {
      ordered.unshift(props.value);
    }
    return ordered;
  });

  return (
    <div class="inline-flex items-center gap-1.5">
      <span class="text-muted-foreground text-[11px]">From</span>
      <Menu
        onOpenChange={(open) => {
          if (open) {
            void loadBranches();
          }
        }}
      >
        <MenuTrigger
          aria-label="Source branch"
          class="border-border/70 bg-secondary/50 text-foreground hover:bg-secondary inline-flex items-center gap-1 rounded border px-1.5 py-0.5 font-mono text-[11px] transition-colors disabled:opacity-50"
          disabled={props.disabled}
        >
          <span class="max-w-44 truncate">{props.value}</span>
          <span class="text-muted-foreground inline-flex shrink-0">
            <FiChevronDown aria-hidden="true" size={12} />
          </span>
        </MenuTrigger>
        <MenuContent
          class="border-border bg-popover text-popover-foreground z-40 max-h-56 min-w-44 overflow-y-auto rounded-md border p-1 shadow-lg outline-none"
          sideOffset={4}
        >
          <MenuRadioGroup
            onValueChange={(nextBranch) => {
              if (nextBranch.length > 0 && nextBranch !== props.value) {
                props.onChange(nextBranch);
              }
            }}
            value={props.value}
          >
            <For each={options()}>
              {(branch) => (
                <MenuRadioItem
                  class="data-highlighted:bg-accent flex cursor-pointer items-center justify-between gap-2 rounded px-2 py-1 text-left font-mono text-[11px] outline-none"
                  closeOnSelect
                  value={branch}
                >
                  <span class="truncate">{branch}</span>
                  <MenuItemIndicator>
                    <span class="text-primary inline-flex shrink-0">
                      <FiCheck aria-hidden="true" size={12} />
                    </span>
                  </MenuItemIndicator>
                </MenuRadioItem>
              )}
            </For>
          </MenuRadioGroup>
          <Show when={loading()}>
            <div class="text-muted-foreground px-2 py-1 text-[10px]">Loading branches…</div>
          </Show>
        </MenuContent>
      </Menu>
    </div>
  );
};
