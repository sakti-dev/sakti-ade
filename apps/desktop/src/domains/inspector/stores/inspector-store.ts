import { createSignal } from "solid-js";

export const INSPECTOR_PANES = ["files", "context"] as const;

export type InspectorPane = (typeof INSPECTOR_PANES)[number];

export const INSPECTOR_PANE_LABELS: Record<InspectorPane, string> = {
  files: "Files",
  context: "Context",
};

const [activePane, setActivePane] = createSignal<InspectorPane>("files");

export interface FileTreeEntry {
  depth: number;
  name: string;
}

export const FILE_TREE: FileTreeEntry[] = [
  { depth: 0, name: ".agents" },
  { depth: 0, name: ".gemini" },
  { depth: 0, name: ".impeccable" },
  { depth: 0, name: "prototype" },
  { depth: 1, name: "PRODUCT.md" },
];

export { activePane, setActivePane };
