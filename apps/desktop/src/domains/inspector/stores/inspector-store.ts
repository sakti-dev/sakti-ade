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
  { depth: 0, name: "apps" },
  { depth: 1, name: "desktop" },
  { depth: 2, name: "electron" },
  { depth: 3, name: "main/index.ts" },
  { depth: 2, name: "src" },
  { depth: 3, name: "domains" },
  { depth: 4, name: "chat/components/chat-view.tsx" },
  { depth: 4, name: "inspector/components/files-pane.tsx" },
  { depth: 4, name: "tabs/components/workspace-tabs.tsx" },
  { depth: 4, name: "workspace/components/workspace-sidebar.tsx" },
  { depth: 3, name: "shared" },
  { depth: 4, name: "ui/popover.tsx" },
  { depth: 4, name: "ui/tree.tsx" },
  { depth: 3, name: "app.tsx" },
  { depth: 0, name: "DESIGN.md" },
  { depth: 0, name: "GLOSSARY.md" },
  { depth: 0, name: "PRODUCT.md" },
];

export { activePane, setActivePane };
