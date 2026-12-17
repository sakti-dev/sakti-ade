import { cleanup, effect, keymap, signal, Storage, type Signal } from "nsh";
import { loadAgentCatalog, type AgentDescriptor, type AgentSelection } from "./api";

const favoritesKey = "sakti.composer.favorite-models";
const favoriteFilter = "favorites";
const favorites = signal<string[]>([]);
let loadedFavorites = false;
let editedFavorites = false;
let writeFavorites = Promise.resolve();

function loadFavorites() {
  if (loadedFavorites) return;
  loadedFavorites = true;
  void Storage.getItem(favoritesKey)
    .then((saved) => {
      if (editedFavorites || !saved) return;
      const parsed: unknown = JSON.parse(saved);
      if (Array.isArray(parsed) && parsed.every((entry) => typeof entry === "string")) {
        favorites.set(parsed);
      }
    })
    .catch(() => {});
}

function toggleFavorite(id: string) {
  editedFavorites = true;
  const next = favorites().includes(id)
    ? favorites().filter((entry) => entry !== id)
    : [...favorites(), id];
  favorites.set(next);
  writeFavorites = writeFavorites
    .then(() => Storage.setItem(favoritesKey, JSON.stringify(next)))
    .catch(() => {});
}

function modelsFor(agent: AgentDescriptor) {
  return agent.models.length ? agent.models : [{ model_id: null, name: "Runtime default model" }];
}

export function optionLabel(value: string) {
  if (value === "xhigh") return "Extra High";
  const words = value.replace(/[_-]+/g, " ");
  return words.charAt(0).toUpperCase() + words.slice(1);
}

export function useModelPicker(
  settings?: {
    agents: () => AgentDescriptor[];
    selection: Signal<AgentSelection | null>;
    isDisabled: (id: string) => boolean;
  },
  include: (agent: AgentDescriptor) => boolean = () => true,
) {
  const open = signal(false);
  const loading = signal(false);
  const failed = signal(false);
  const catalog = signal<AgentDescriptor[]>([]);
  const agents = () => settings?.agents() ?? catalog();
  const filter = signal("");
  const query = signal("");
  const selection = settings?.selection ?? signal<AgentSelection | null>(null);
  let active: AbortController | undefined;
  let disposed = false;
  loadFavorites();
  cleanup(() => {
    disposed = true;
    active?.abort();
  });

  const choices = () =>
    agents().flatMap((agent) =>
      (settings
        ? [{ model_id: null, name: "Runtime default model" }, ...agent.models]
        : modelsFor(agent)
      ).map((model) => ({
        id: JSON.stringify([agent.agent_id, model.model_id]),
        agent,
        model,
      })),
    );
  const selected = () => {
    const current = selection()?.configuration;
    return choices().find(
      ({ agent, model }) =>
        agent.agent_id === current?.agent_id && model.model_id === current.model,
    );
  };
  const filtered = () =>
    choices().filter(({ agent, id }) =>
      filter() === favoriteFilter ? favorites().includes(id) : agent.agent_id === filter(),
    );
  const disabled = (agent: AgentDescriptor) =>
    loading() ||
    (settings
      ? agent.availability === "unsupported" || settings.isDisabled(agent.agent_id)
      : agent.availability !== "available");
  const select = (id: string) => {
    const choice = choices().find((entry) => entry.id === id);
    if (!choice || disabled(choice.agent) || selected()?.id === id) return;
    selection.set({
      profile_id: null,
      configuration: { agent_id: choice.agent.agent_id, model: choice.model.model_id, options: {} },
    });
  };

  async function load() {
    if (active) return;
    const controller = new AbortController();
    active = controller;
    loading.set(true);
    failed.set(false);
    try {
      const response = await loadAgentCatalog(controller.signal);
      if (disposed) return;
      const supported = response.agents.filter(
        (agent) => agent.availability !== "unsupported" && include(agent),
      );
      catalog.set(supported);
      if (!filter()) {
        const first = supported.find((agent) => agent.availability === "available") ?? supported[0];
        filter.set(first?.agent_id ?? favoriteFilter);
      }
    } catch {
      if (!disposed) failed.set(true);
    } finally {
      active = undefined;
      if (!disposed) loading.set(false);
    }
  }

  const rows = () => {
    const term = query().trim().toLowerCase();
    let enabled = 0;
    return filtered()
      .filter(({ agent, model }) =>
        [model.name, model.model_id, agent.name].some((label) =>
          label?.toLowerCase().includes(term),
        ),
      )
      .map((choice) => {
        const unavailable = disabled(choice.agent);
        const shortcut = !unavailable && ++enabled <= 7 ? `mod+${enabled}` : undefined;
        return { ...choice, disabled: unavailable, shortcut };
      });
  };

  effect(() => {
    if (!open()) return;
    for (const row of rows()) {
      if (row.shortcut) {
        cleanup(
          keymap.bind(row.shortcut, () => select(row.id), { when: "always", overFocused: true }),
        );
      }
    }
  });

  return {
    open,
    loading,
    failed,
    agents,
    filter,
    query,
    favorites,
    selection,
    selected,
    rows,
    select,
    load,
    favoriteFilter,
    setOpen(next: boolean) {
      open.set(next);
      if (next && settings) {
        const current = selection()?.configuration.agent_id;
        const available = agents();
        filter.set(
          available.find((agent) => agent.agent_id === current)?.agent_id ??
            available.find((agent) => !disabled(agent))?.agent_id ??
            available[0]?.agent_id ??
            favoriteFilter,
        );
      } else if (next) void load();
      if (!next) query.set("");
    },
    chooseFilter(id: string) {
      filter.set(id);
      query.set("");
    },
    toggleFavorite,
    chooseOption(id: string, value?: string) {
      const current = selection();
      if (!current) return;
      const options = { ...current.configuration.options };
      if (value === undefined) delete options[id];
      else
        Object.defineProperty(options, id, {
          value,
          enumerable: true,
          configurable: true,
          writable: true,
        });
      selection.set({ profile_id: null, configuration: { ...current.configuration, options } });
    },
  };
}
