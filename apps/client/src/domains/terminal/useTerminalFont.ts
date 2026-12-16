import { signal, Storage } from "nsh";
import { TerminalFonts } from "sakti-local-terminal";

const storageKey = "sakti.terminal.font";

export function useTerminalFont() {
  const override = signal("");
  const automatic = signal<string | null>(null);
  const loading = signal(true);
  const saving = signal(false);
  const error = signal("");

  void Storage.getItem(storageKey)
    .then((saved) => override.set(saved ?? ""))
    .catch(() => error.set("Could not load the saved terminal font."))
    .finally(() => loading.set(false));
  void Promise.resolve()
    .then(() => TerminalFonts.detect())
    .then((family) => automatic.set(family ?? null))
    .catch(() => {});

  return {
    override,
    automatic,
    loading,
    saving,
    error,
    family: () => override() || automatic(),
    async save(value: string) {
      if (loading() || saving()) return;
      const family = value.trim();
      saving.set(true);
      error.set("");
      try {
        await Storage.setItem(storageKey, family);
        override.set(family);
      } catch {
        error.set("Could not save the terminal font.");
      } finally {
        saving.set(false);
      }
    },
  };
}
