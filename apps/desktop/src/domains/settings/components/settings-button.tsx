import { FiSettings } from "solid-icons/fi";
import { For, createSignal } from "solid-js";

import { Button } from "~/shared/ui/button";
import { Popover, PopoverContent } from "~/shared/ui/popover";

import {
  MEMORY_MODES,
  MEMORY_MODE_LABELS,
  THEME_MODES,
  THEME_MODE_LABELS,
  memoryMode,
  setMemoryMode,
  setThemeMode,
  themeMode,
} from "../stores/settings-store";
import type { MemoryMode, ThemeMode } from "../stores/settings-store";

const MemoryModePicker = () => (
  <div>
    <div class="text-muted-foreground text-[11px] font-medium tracking-wider uppercase">
      Memory Mode
    </div>
    <fieldset class="mt-2">
      <legend class="sr-only">Memory mode</legend>
      <div class="border-border bg-background flex gap-1 rounded-md border p-1">
        <For each={MEMORY_MODES}>
          {(mode: MemoryMode) => {
            const isChecked = () => memoryMode() === mode;

            return (
              <label
                class={`flex-1 cursor-pointer rounded-sm px-2 py-1 text-center text-[11px] font-medium transition-colors ${
                  isChecked()
                    ? "bg-secondary text-foreground"
                    : "text-muted-foreground hover:bg-secondary hover:text-foreground"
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
    <p class="text-muted-foreground mt-2 text-[11px] leading-4">
      Applies to every Inspector Context view.
    </p>
  </div>
);

const ThemeModePicker = () => (
  <div>
    <div class="text-muted-foreground text-[11px] font-medium tracking-wider uppercase">
      Theme
    </div>
    <fieldset class="mt-2">
      <legend class="sr-only">Theme</legend>
      <div class="border-border bg-background flex gap-1 rounded-md border p-1">
        <For each={THEME_MODES}>
          {(mode: ThemeMode) => {
            const isChecked = () => themeMode() === mode;

            return (
              <label
                class={`flex-1 cursor-pointer rounded-sm px-2 py-1 text-center text-[11px] font-medium transition-colors ${
                  isChecked()
                    ? "bg-secondary text-secondary-foreground"
                    : "text-muted-foreground hover:bg-accent hover:text-accent-foreground"
                }`}
              >
                <input
                  checked={isChecked()}
                  class="sr-only"
                  name="theme-mode"
                  onChange={() => setThemeMode(mode)}
                  type="radio"
                  value={mode}
                />
                {THEME_MODE_LABELS[mode]}
              </label>
            );
          }}
        </For>
      </div>
    </fieldset>
  </div>
);

const SettingsPanel = (props: { open: boolean; onDismiss: () => void }) => (
  <PopoverContent
    class="bg-muted absolute top-[calc(100%+6px)] right-0 z-20 w-60"
    open={props.open}
  >
    <section aria-label="Settings">
      <h2 class="text-foreground text-xs font-semibold">Settings</h2>
      <div class="mt-3">
        <ThemeModePicker />
      </div>
      <div class="mt-3">
        <MemoryModePicker />
      </div>
      <Button
        class="mt-3 w-full"
        onClick={() => props.onDismiss()}
        size="sm"
        variant="outline"
      >
        Done
      </Button>
    </section>
  </PopoverContent>
);

export const SettingsButton = () => {
  const [open, setOpen] = createSignal(false);

  return (
    <Popover open={open()}>
      <Button
        aria-expanded={open() ? "true" : "false"}
        aria-label="Settings"
        onClick={() => setOpen((prev) => !prev)}
        size="icon"
        title="Settings"
        variant="ghost"
      >
        <FiSettings size={16} />
      </Button>
      <SettingsPanel onDismiss={() => setOpen(false)} open={open()} />
    </Popover>
  );
};
