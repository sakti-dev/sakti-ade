import { batch, effect, resource, signal } from "nsh";
import {
  installSkill,
  listInstalled,
  loadCatalog,
  setSkillEnabled,
  type CatalogSkill,
  type CatalogView,
  type InstalledSkill,
} from "./api";

export function useSkills() {
  const view = signal<CatalogView>("all");
  const query = signal("");
  const search = signal("");
  const page = signal(0);
  const busy = signal("");
  const mutationError = signal("");
  const failedDisable = signal<{ source: string | null } | undefined>(undefined);
  effect(() => {
    const next = query().trim();
    const timer = setTimeout(
      () =>
        batch(() => {
          page.set(0);
          search.set(next.length >= 2 ? next : "");
        }),
      350,
    );
    return () => clearTimeout(timer);
  });
  const catalog = resource(
    () => ({ view: view(), search: search(), page: page() }),
    (next, { signal }) => loadCatalog(next.view, next.search, next.page, signal),
  );
  const installed = resource(({ signal }) => listInstalled("managed", signal));
  const local = resource(({ signal }) => listInstalled("local", signal));
  const overrides = signal<Record<string, InstalledSkill>>({});
  const allInstalled = () =>
    Array.from(
      new Map(
        [...(installed() ?? []), ...(local() ?? []), ...Object.values(overrides())].map((item) => [
          item.id,
          item,
        ]),
      ).values(),
    );
  const installedMatch = (item: CatalogSkill) =>
    allInstalled().some(
      (entry) =>
        entry.source?.toLowerCase() === item.source.toLowerCase() && entry.slug === item.slug,
    );
  const [previous, next] = [() => page.set(Math.max(0, page() - 1)), () => page.set(page() + 1)];
  function applySkill(item: InstalledSkill) {
    overrides.set({ ...overrides(), [item.id]: item });
  }
  async function save(key: string, run: () => Promise<void>) {
    if (busy()) return;
    busy.set(key);
    mutationError.set("");
    failedDisable.set(undefined);
    try {
      await run();
    } catch (error) {
      mutationError.set(error instanceof Error ? error.message : "Could not save skill.");
    } finally {
      busy.set("");
    }
  }
  const skillsInSource = (source: string | null) =>
    allInstalled().filter((item) => item.source === source);
  const sourceActionKey = (source: string | null) => `toggle-source:${source ?? ""}`;
  function toggleSource(source: string | null, enabled: boolean) {
    void save(sourceActionKey(source), async () => {
      const skills = skillsInSource(source).filter((item) => item.enabled !== enabled);
      let failed = 0;
      for (const skill of skills) {
        try {
          applySkill(await setSkillEnabled(skill.id, enabled));
        } catch {
          failed++;
        }
      }
      if (failed > 0) {
        if (!enabled) failedDisable.set({ source });
        throw new Error(
          `Could not ${enabled ? "enable" : "disable"} ${failed} of ${skills.length} skills. Use the group switch to retry.`,
        );
      }
    });
  }
  return {
    view,
    query,
    page,
    catalog,
    installed,
    local,
    allInstalled,
    installedMatch,
    busy,
    mutationError,
    previous,
    next,
    select: (value: CatalogView) =>
      batch(() => {
        page.set(0);
        view.set(value);
      }),
    install: (item: CatalogSkill) =>
      void save(item.id, async () => applySkill(await installSkill(item))),
    toggle: (id: string, enabled: boolean) =>
      void save(id, async () => applySkill(await setSkillEnabled(id, enabled))),
    sourceStatus: (source: string | null) => {
      const skills = skillsInSource(source);
      const enabled = skills.filter((skill) => skill.enabled).length;
      return {
        total: skills.length,
        enabled,
        updating: busy() === sourceActionKey(source),
        // Keep the switch on after a failed disable so switching it off retries.
        checked: enabled === skills.length || failedDisable()?.source === source,
      };
    },
    toggleSource,
  };
}
