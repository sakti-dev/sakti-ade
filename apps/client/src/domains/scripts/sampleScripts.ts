import type { TreeItem } from "nsh/base";

export const splitId = "app-and-logs";
export const splitScripts = [
  { id: "app", label: "app", command: "bun app:dev", icon: "app" },
  { id: "logs", label: "logs", command: "bun app:log", icon: "logs" },
] as const;
const standaloneScripts = [
  { id: "api", label: "api", command: "bun api:dev", icon: "service" },
  { id: "ai", label: "AI", command: "bun ai:dev", icon: "service" },
] as const;

export const scriptsById = new Map(
  [...standaloneScripts, ...splitScripts].map((script): [string, typeof script] => [
    script.id,
    script,
  ]),
);

export const scriptTree: TreeItem[] = [
  ...standaloneScripts,
  { id: splitId, label: "app, logs", children: [...splitScripts] },
];
