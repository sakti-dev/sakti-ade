import { For, Show, createSignal } from "solid-js";

import { Button } from "../../../shared/ui/button";
import { Gear } from "../../../shared/ui/icons";
import {
  MEMORY_MODES,
  MEMORY_MODE_LABELS,
  memoryMode,
  setMemoryMode,
} from "../stores/settings-store";
import type { MemoryMode } from "../stores/settings-store";

const MemoryModePicker = () => (
  <div>
    <div class="text-[11px] font-medium tracking-wider text-[#9ca3af] uppercase">
      Memory Mode
    </div>
    <fieldset class="mt-2">
      <legend class="sr-only">Memory mode</legend>
      <div class="flex gap-1 rounded-md border border-[#27272c] bg-[#141416] p-1">
        <For each={MEMORY_MODES}>
          {(mode: MemoryMode) => {
            const isChecked = () => memoryMode() === mode;

            return (
              <label
                class={`flex-1 cursor-pointer rounded-sm px-2 py-1 text-center text-[11px] font-medium transition-colors ${
                  isChecked()
                    ? "bg-[#27272c] text-[#ececef]"
                    : "text-[#9ca3af] hover:bg-[#27272c] hover:text-[#ececef]"
                }`}
              >
                <input
                  checked={isChecked()}
                  class="sr-only"
                  name="memory-mode"
                  onChange={() => setMemoryMode(mode)}
                  type="radio"
                  value={mode}
                />
                {MEMORY_MODE_LABELS[mode]}
              </label>
            );
          }}
        </For>
      </div>
    </fieldset>
    <p class="mt-2 text-[11px] leading-4 text-[#9ca3af]">
      Applies to every Inspector Context view.
    </p>
  </div>
);

const SettingsPanel = (props: { onDismiss: () => void }) => (
  <section
    aria-label="Settings"
    class="absolute top-[calc(100%+6px)] right-0 z-20 w-60 rounded-lg border border-[#27272c] bg-[#1b1b1e] p-3 shadow-lg"
  >
    <h2 class="text-xs font-semibold text-[#ececef]">Settings</h2>
    <div class="mt-3">
      <MemoryModePicker />
    </div>
    <button
      class="mt-3 w-full cursor-pointer rounded-md border border-[#27272c] px-2 py-1 text-[11px] text-[#a1a1aa] hover:bg-[#27272c] hover:text-[#ececef]"
      onClick={() => props.onDismiss()}
      type="button"
    >
      Done
    </button>
  </section>
);

export const SettingsButton = () => {
  const [open, setOpen] = createSignal(false);

  return (
    <div class="relative">
      <Button
        aria-expanded={open() ? "true" : "false"}
        aria-label="Settings"
        onClick={() => setOpen((prev) => !prev)}
        size="icon"
        title="Settings"
        variant="ghost"
      >
        <Gear class="h-4 w-4" />
      </Button>
      <Show when={open()}>
        <SettingsPanel onDismiss={() => setOpen(false)} />
      </Show>
    </div>
  );
};
