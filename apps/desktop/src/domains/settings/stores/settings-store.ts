import { createSignal } from "solid-js";

export {
  COLOR_MODES as THEME_MODES,
  COLOR_MODE_LABELS as THEME_MODE_LABELS,
  colorMode as themeMode,
  setColorMode as setThemeMode,
} from "~/shared/lib/color-mode";
export type { ColorMode as ThemeMode } from "~/shared/lib/color-mode";

export const MEMORY_MODES = ["standard", "observational"] as const;

export type MemoryMode = (typeof MEMORY_MODES)[number];

export const MEMORY_MODE_LABELS: Record<MemoryMode, string> = {
  standard: "Standard Memory",
  observational: "Observational Memory",
};

export interface AgentProfile {
  id: string;
  name: string;
  orchestrator: string;
  leadModel: string;
  workerModel: string;
}

export const DEFAULT_PROFILES: AgentProfile[] = [
  {
    id: "balanced",
    name: "Balanced",
    orchestrator: "Orca",
    leadModel: "Gemini 4",
    workerModel: "Mistral Vibe",
  },
  {
    id: "deep",
    name: "Deep",
    orchestrator: "Orca",
    leadModel: "Opus 4",
    workerModel: "Sonnet 4",
  },
  {
    id: "fast",
    name: "Fast",
    orchestrator: "Orca",
    leadModel: "Flash",
    workerModel: "Mistral Vibe",
  },
];

const [memoryMode, setMemoryMode] = createSignal<MemoryMode>("standard");
const [activeProfileId, setActiveProfileId] = createSignal<string>("balanced");

const activeProfile = (): AgentProfile =>
  DEFAULT_PROFILES.find((p) => p.id === activeProfileId()) ?? {
    id: "balanced",
    name: "Balanced",
    orchestrator: "Orca",
    leadModel: "Gemini 4",
    workerModel: "Mistral Vibe",
  };

export {
  activeProfile,
  activeProfileId,
  memoryMode,
  setActiveProfileId,
  setMemoryMode,
};
