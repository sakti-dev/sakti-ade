import { For, Show, createSignal } from "solid-js";

import { FILE_TREE } from "../stores/inspector-store";

const FilesPane = () => {
  const [query, setQuery] = createSignal("");
  const normalizedQuery = () => query().trim().toLowerCase();
  const visibleEntries = () =>
    FILE_TREE.filter((entry) =>
      entry.name.toLowerCase().includes(normalizedQuery())
    );

  return (
    <div>
      <input
        aria-label="Find files"
        class="w-full rounded-md border border-[#27272c] bg-[#141416] px-2 py-1 text-xs text-[#ececef] placeholder:text-[#6b7280] focus:border-[#3b82f6] focus:outline-none"
        onInput={(event) => setQuery(event.currentTarget.value)}
        placeholder="Find files"
        type="text"
        value={query()}
      />
      <ul aria-label="File tree" class="mt-2 space-y-0.5">
        <For each={visibleEntries()}>
          {(entry) => (
            <li
              class="truncate rounded-sm px-2 py-1 text-xs text-[#d4d4d8] hover:bg-[#222226]"
              style={{ "padding-left": `${8 + entry.depth * 12}px` }}
              title={entry.name}
            >
              {entry.name}
            </li>
          )}
        </For>
      </ul>
      <Show when={visibleEntries().length === 0}>
        <p class="mt-2 px-2 text-xs text-[#6b7280]">No files match.</p>
      </Show>
    </div>
  );
};

export { FilesPane };
