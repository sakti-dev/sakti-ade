import { signal, Storage } from "nsh";
import {
  loadModelPreferences,
  saveModelPreferences,
  type AgentDescriptor,
  type ModelPreferences,
} from "./api";

const byRuntime = signal(new Map<string, ModelPreferences>());
const loading = new Map<string, Promise<void>>();
const saving = signal(new Set<string>());
const legacy = signal<string[]>([]);
const favoritesKey = "sakti.composer.favorite-models";
let initialized = false;
let legacyWrite = Promise.resolve();

export function loadLegacyFavorites() {
  if (initialized) return;
  initialized = true;
  void Storage.getItem(favoritesKey)
    .then((saved) => {
      if (!saved || legacy().length) return;
      const entries: unknown = JSON.parse(saved);
      if (Array.isArray(entries) && entries.every((entry) => typeof entry === "string"))
        legacy.set(entries);
    })
    .catch(() => {});
}

export function modelKey(agent: string, model: string | null) {
  return JSON.stringify([agent, model]);
}

export function modelPreferences(agent: string) {
  return byRuntime().get(agent);
}

function publish(agent: string, prefs: ModelPreferences) {
  byRuntime.set(new Map(byRuntime()).set(agent, prefs));
}

export function refreshModelPreferences(agent: string) {
  const active = loading.get(agent);
  if (active) return active;
  if (saving().has(agent)) return Promise.resolve();
  const job = loadModelPreferences(agent, new AbortController().signal)
    .then((result) => {
      if (!saving().has(agent) && result.revision >= (modelPreferences(agent)?.revision ?? 0))
        publish(agent, result);
    })
    .catch(() => {})
    .finally(() => loading.delete(agent));
  loading.set(agent, job);
  return job;
}

export function modelSaving(agent: string) {
  return saving().has(agent);
}

export function effectiveFavorites(agent: string) {
  const saved = modelPreferences(agent);
  if (saved?.revision) return saved.favorites;
  const prefix = JSON.stringify([agent]).slice(0, -1) + ",";
  return legacy().flatMap((key) => {
    if (!key.startsWith(prefix)) return [];
    try {
      const [, id] = JSON.parse(key);
      return typeof id === "string" ? [id] : [];
    } catch {
      return [];
    }
  });
}

export function modelFavorite(agent: string, model: string | null) {
  return model === null
    ? legacy().includes(modelKey(agent, null))
    : effectiveFavorites(agent).includes(model);
}

export async function changeModelPreferences(
  agent: string,
  change: (prefs: ModelPreferences) => ModelPreferences,
) {
  const previous = modelPreferences(agent);
  if (!previous || modelSaving(agent)) return false;
  saving.set(new Set(saving()).add(agent));
  const next = change({ ...previous, favorites: effectiveFavorites(agent) });
  publish(agent, { ...next, revision: previous.revision + 1 });
  let success = false;
  try {
    publish(agent, await saveModelPreferences(agent, next, new AbortController().signal));
    success = true;
  } catch {
    publish(agent, previous);
  } finally {
    const active = new Set(saving());
    active.delete(agent);
    saving.set(active);
  }
  if (!success) await refreshModelPreferences(agent);
  return success;
}

export function toggleModelFavorite(agent: string, model: string | null) {
  const toggle = (values: string[], id: string) =>
    values.includes(id) ? values.filter((value) => value !== id) : [...values, id];
  if (model !== null && modelPreferences(agent)) {
    return changeModelPreferences(agent, (prefs) => ({
      ...prefs,
      favorites: toggle(prefs.favorites, model),
    }));
  }
  const next = toggle(legacy(), modelKey(agent, model));
  legacy.set(next);
  legacyWrite = legacyWrite
    .then(() => Storage.setItem(favoritesKey, JSON.stringify(next)))
    .catch(() => {});
  return Promise.resolve(true);
}

export function configuredModels(agent: AgentDescriptor) {
  const saved = modelPreferences(agent.agent_id);
  const models = new Map(
    agent.models.map((model) => [model.model_id, { ...model, custom: false }]),
  );
  for (const model_id of saved?.custom ?? []) {
    if (!models.has(model_id)) models.set(model_id, { model_id, name: model_id, custom: true });
  }
  const ordered = (saved?.order ?? []).flatMap((id) => {
    const model = models.get(id);
    models.delete(id);
    return model ? [model] : [];
  });
  return [...ordered, ...models.values()];
}
