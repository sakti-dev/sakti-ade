import { For, Show, createSignal } from "solid-js";

import { memoryMode } from "../../settings/stores/settings-store";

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
    <div class="rounded-md border border-[#27272c] bg-[#141416]">
      <button
        aria-expanded={open() ? "true" : "false"}
        class="w-full px-2 py-1.5 text-left hover:bg-[#222226]"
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
          <span class="font-mono text-[10px] text-[#9ca3af]">
            {props.entry.tokens} {open() ? "⌄" : "›"}
          </span>
        </div>
        <div class="mt-0.5 truncate text-[11px] text-[#a1a1aa]">
          {props.entry.preview}
        </div>
      </button>
      <Show when={open()}>
        <pre class="overflow-x-auto border-t border-[#27272c] px-2 py-1.5 font-mono text-[10px] leading-4 whitespace-pre-wrap text-[#9ca3af]">
          {props.entry.body}
        </pre>
      </Show>
    </div>
  );
};

const StandardMemoryView = () => (
  <div aria-label="Standard Memory">
    <div class="rounded-lg border border-[#27272c] bg-[#141416] p-3">
      <div class="text-[11px] font-semibold text-[#a1a1aa]">
        Standard Memory
      </div>
      <div class="mt-1.5 flex items-baseline justify-between">
        <span class="text-xs font-semibold text-[#ececef]">9.2% used</span>
        <span class="font-mono text-[10px] text-[#9ca3af]">18,420 / 200k</span>
      </div>
      <div class="mt-1.5 flex h-1.5 w-full overflow-hidden rounded-full bg-[#27272c]">
        <div class="h-full bg-[#6366f1]" style={{ width: "4%" }} />
        <div class="h-full bg-[#3b82f6]" style={{ width: "2%" }} />
        <div class="h-full bg-[#22c55e]" style={{ width: "3.2%" }} />
      </div>
    </div>

    <div class="mt-3 text-[11px] font-medium tracking-wider text-[#9ca3af] uppercase">
      System
    </div>
    <div class="mt-1.5 space-y-1.5">
      <PayloadItem entry={STANDARD_PAYLOADS[0]} />
    </div>

    <div class="mt-3 text-[11px] font-medium tracking-wider text-[#9ca3af] uppercase">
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
    <div class="rounded-lg border border-[#27272c] bg-[#141416] p-3">
      <div class="text-[11px] font-semibold text-[#a1a1aa]">
        Observational Memory
      </div>
      <div class="mt-2 grid grid-cols-2 gap-2">
        <div>
          <div class="text-[10px] font-semibold tracking-wider text-[#9ca3af]">
            MESSAGES
          </div>
          <div class="mt-1 flex h-1.5 w-full overflow-hidden rounded-full bg-[#27272c]">
            <div class="h-full bg-[#6366f1]" style={{ width: "18%" }} />
            <div class="h-full bg-[#3b82f6]" style={{ width: "14%" }} />
            <div class="h-full bg-[#22c55e]" style={{ width: "19%" }} />
          </div>
          <div class="mt-1 flex items-baseline justify-between">
            <span class="text-[11px] font-semibold text-[#ececef]">51%</span>
            <span class="font-mono text-[10px] text-[#9ca3af]">
              15.2k / 30k
            </span>
          </div>
        </div>
        <div>
          <div class="text-[10px] font-semibold tracking-wider text-[#9ca3af]">
            OBSERVATIONS
          </div>
          <div class="mt-1 flex h-1.5 w-full overflow-hidden rounded-full bg-[#27272c]">
            <div class="h-full bg-[#10b981]" style={{ width: "45%" }} />
          </div>
          <div class="mt-1 flex items-baseline justify-between">
            <span class="text-[11px] font-semibold text-[#ececef]">45%</span>
            <span class="font-mono text-[10px] text-[#9ca3af]">
              17.9k / 40k
            </span>
          </div>
        </div>
      </div>
    </div>

    <div class="mt-3 text-[11px] font-medium tracking-wider text-[#9ca3af] uppercase">
      System
    </div>
    <div class="mt-1.5 space-y-1.5">
      <PayloadItem entry={OBSERVATIONAL_PAYLOADS[0]} />
    </div>

    <div class="mt-3 text-[11px] font-medium tracking-wider text-[#9ca3af] uppercase">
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
