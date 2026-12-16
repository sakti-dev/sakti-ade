import { signal, Text, View } from "nsh";
import { Input } from "nsh/base";
import { ActionButton } from "~/shared/ui/plan-controls";
import type { useTerminalFont } from "./useTerminalFont";

export function TerminalFontSettings(props: { font: ReturnType<typeof useTerminalFont> }) {
  const font = props.font;
  const edited = signal<string | null>(null);
  const value = () => edited() ?? font.override();
  const busy = () => font.loading() || font.saving();
  const save = () => void font.save(value());

  return (
    <View class="shrink-0 gap-2 border-b border-border px-4 py-3">
      <Text class="text-sm font-semibold text-foreground">Terminal font</Text>
      <View class="max-w-md flex-row items-center gap-2">
        <Input
          accessibilityLabel="Terminal font family"
          class="min-w-0 flex-1 rounded-(--radius) border border-input bg-background px-3 py-2 text-sm text-foreground focus-visible:ring-2 focus-visible:ring-ring"
          disabled={busy()}
          placeholder="Auto"
          value={value()}
          onChange={({ value }) => edited.set(value)}
          onSubmit={save}
        />
        <ActionButton
          label="Save font"
          disabled={busy() || value().trim() === font.override()}
          onPress={save}
        />
      </View>
      <Text class="text-xs text-muted-foreground">
        {font.error() || `Leave blank for Auto (${font.automatic() ?? "system monospace"}).`}
      </Text>
    </View>
  );
}
