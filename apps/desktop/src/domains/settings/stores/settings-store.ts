import { createSignal } from "solid-js";

export const MEMORY_MODES = ["standard", "observational"] as const;

export type MemoryMode = (typeof MEMORY_MODES)[number];

export const MEMORY_MODE_LABELS: Record<MemoryMode, string> = {
  standard: "Standard Memory",
  observational: "Observational Memory",
};

const [memoryMode, setMemoryMode] = createSignal<MemoryMode>("standard");

export { memoryMode, setMemoryMode };
