import { For, Show, createSignal } from "solid-js";

import { memoryMode } from "~/domains/settings/stores/settings-store";

type PayloadRole = "system" | "user" | "tool" | "assistant" | "observation";

const ROLE_COLORS: Record<PayloadRole, string> = {
  system: "#818cf8",
  user: "#60a5fa",
  tool: "#f59e0b",
  assistant: "#22c55e",
  observation: "#10b981",
};

interface PayloadEntry {
  body: string;
  preview: string;
  role: PayloadRole;
  roleLabel: string;
  tokens: string;
}

const STANDARD_PAYLOADS: PayloadEntry[] = [
  {
    body: '{"role":"system","content":"You are Sakti Code, a desktop coding agent..."}',
    preview: "You are Sakti Code, a desktop coding agent...",
    role: "system",
    roleLabel: "SYSTEM",
    tokens: "8,000 tok",
  },
  {
    body: '{"role":"user","content":"Simplify the session store so each workspace only tracks active threads..."}',
    preview:
      "Simplify the session store so each workspace only tracks active threads...",
    role: "user",
    roleLabel: "USER",
    tokens: "4,020 tok",
  },
  {
    body: '{"tool":"edit_file","path":"src/stores/session.ts","diff":"+1 / -2"}',
    preview: "src/stores/session.ts (+1 / -2)",
    role: "tool",
    roleLabel: "TOOL · EDIT",
    tokens: "2,140 tok",
  },
  {
    body: '{"role":"assistant","content":"Removed the nested tab hierarchy in src/stores/session.ts..."}',
    preview: "Removed the nested tab hierarchy in src/stores/session.ts...",
    role: "assistant",
    roleLabel: "ASSISTANT",
    tokens: "4,260 tok",
  },
];

const OBSERVATIONAL_PAYLOADS: PayloadEntry[] = [
  {
    body: '{"role":"system","content":"You are Sakti Code, a desktop coding agent..."}',
    preview: "You are Sakti Code, a desktop coding agent...",
    role: "system",
    roleLabel: "SYSTEM",
    tokens: "8,000 tok",
  },
  {
    body: "• 02:14 — User requested typed IPC channels for worktree & PTY. • 02:15 — Assistant inspected packages/server & preload; added typed invoke/on wrappers. • 02:18 — User reported stale tab state in workspace-layout.tsx.",
    preview:
      "Compacted: IPC bridge setup, preload types, and initial store audit...",
    role: "observation",
    roleLabel: "OBSERVATION · 4 TURNS",
    tokens: "1,840 tok",
  },
  {
    body: '{"role":"user","content":"Simplify the session store so each workspace only tracks active threads..."}',
    preview:
      "Simplify the session store so each workspace only tracks active threads...",
    role: "user",
    roleLabel: "USER",
    tokens: "4,020 tok",
  },
];

const PayloadItem = (props: { entry: PayloadEntry }) => {
  const [open, setOpen] = createSignal(false);

  return (
    <div class="border-border bg-background rounded-md border">
      <button
        aria-expanded={open() ? "true" : "false"}
        class="hover:bg-secondary w-full px-2 py-1.5 text-left"
        onClick={() => setOpen((prev) => !prev)}
        type="button"
      >
        <div class="flex items-center justify-between gap-2">
          <span
            class="text-[10px] font-semibold tracking-wider"
            style={{ color: ROLE_COLORS[props.entry.role] }}
          >
            {props.entry.roleLabel}
          </span>
          <span class="text-muted-foreground font-mono text-[10px]">
            {props.entry.tokens} {open() ? "⌄" : "›"}
          </span>
        </div>
        <div class="text-muted-foreground mt-0.5 truncate text-[11px]">
          {props.entry.preview}
        </div>
      </button>
      <Show when={open()}>
        <pre class="border-border text-muted-foreground overflow-x-auto border-t px-2 py-1.5 font-mono text-[10px] leading-4 whitespace-pre-wrap">
          {props.entry.body}
        </pre>
      </Show>
    </div>
  );
};

const StandardMemoryView = () => (
  <div aria-label="Standard Memory">
    <div class="border-border bg-background rounded-lg border p-3">
      <div class="text-muted-foreground text-[11px] font-semibold">
        Standard Memory
      </div>
      <div class="mt-1.5 flex items-baseline justify-between">
        <span class="text-foreground text-xs font-semibold">9.2% used</span>
        <span class="text-muted-foreground font-mono text-[10px]">
          18,420 / 200k
        </span>
      </div>
      <div class="bg-secondary mt-1.5 flex h-1.5 w-full overflow-hidden rounded-full">
        <div class="h-full bg-[#6366f1]" style={{ width: "4%" }} />
        <div class="h-full bg-[#3b82f6]" style={{ width: "2%" }} />
        <div class="bg-success h-full" style={{ width: "3.2%" }} />
      </div>
    </div>

    <div class="text-muted-foreground mt-3 text-[11px] font-medium tracking-wider uppercase">
      System
    </div>
    <div class="mt-1.5 space-y-1.5">
      <PayloadItem entry={STANDARD_PAYLOADS[0]} />
    </div>

    <div class="text-muted-foreground mt-3 text-[11px] font-medium tracking-wider uppercase">
      History
    </div>
    <div class="mt-1.5 space-y-1.5">
      <For each={STANDARD_PAYLOADS.slice(1)}>
        {(entry) => <PayloadItem entry={entry} />}
      </For>
    </div>
  </div>
);

const ObservationalMemoryView = () => (
  <div aria-label="Observational Memory">
    <div class="border-border bg-background rounded-lg border p-3">
      <div class="text-muted-foreground text-[11px] font-semibold">
        Observational Memory
      </div>
      <div class="mt-2 grid grid-cols-2 gap-2">
        <div>
          <div class="text-muted-foreground text-[10px] font-semibold tracking-wider">
            MESSAGES
          </div>
          <div class="bg-secondary mt-1 flex h-1.5 w-full overflow-hidden rounded-full">
            <div class="h-full bg-[#6366f1]" style={{ width: "18%" }} />
            <div class="h-full bg-[#3b82f6]" style={{ width: "14%" }} />
            <div class="bg-success h-full" style={{ width: "19%" }} />
          </div>
          <div class="mt-1 flex items-baseline justify-between">
            <span class="text-foreground text-[11px] font-semibold">51%</span>
            <span class="text-muted-foreground font-mono text-[10px]">
              15.2k / 30k
            </span>
          </div>
        </div>
        <div>
          <div class="text-muted-foreground text-[10px] font-semibold tracking-wider">
            OBSERVATIONS
          </div>
          <div class="bg-secondary mt-1 flex h-1.5 w-full overflow-hidden rounded-full">
            <div class="h-full bg-[#10b981]" style={{ width: "45%" }} />
          </div>
          <div class="mt-1 flex items-baseline justify-between">
            <span class="text-foreground text-[11px] font-semibold">45%</span>
            <span class="text-muted-foreground font-mono text-[10px]">
              17.9k / 40k
            </span>
          </div>
        </div>
      </div>
    </div>

    <div class="text-muted-foreground mt-3 text-[11px] font-medium tracking-wider uppercase">
      System
    </div>
    <div class="mt-1.5 space-y-1.5">
      <PayloadItem entry={OBSERVATIONAL_PAYLOADS[0]} />
    </div>

    <div class="text-muted-foreground mt-3 text-[11px] font-medium tracking-wider uppercase">
      History
    </div>
    <div class="mt-1.5 space-y-1.5">
      <For each={OBSERVATIONAL_PAYLOADS.slice(1)}>
        {(entry) => <PayloadItem entry={entry} />}
      </For>
    </div>
  </div>
);

const ContextView = () => (
  <section aria-label="Context">
    {memoryMode() === "standard" ? (
      <StandardMemoryView />
    ) : (
      <ObservationalMemoryView />
    )}
  </section>
);

export { ContextView };
