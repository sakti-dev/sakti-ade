import { cleanup, signal, Storage } from "nsh";
import { isProject, type Project } from "../projects-api";

const key = "sakti.projects.recent";

export function useRecentProjects() {
  const entries = signal<Project[]>([]);
  let disposed = false;
  let pending = Storage.getItem(key)
    .then((stored) => {
      const saved: unknown = JSON.parse(stored ?? "[]");
      if (!disposed && Array.isArray(saved)) entries.set(saved.filter(isProject));
    })
    .catch(() => {});
  cleanup(() => {
    disposed = true;
  });

  function update(change: (projects: Project[]) => Project[]) {
    pending = pending
      .then(async () => {
        if (disposed) return;
        const next = change(entries());
        entries.set(next);
        await Storage.setItem(key, JSON.stringify(next));
      })
      .catch(() => {});
  }

  return {
    entries,
    opened: (project: Project, replacing?: string) =>
      update((items) => [
        project,
        ...items.filter(
          (item) => item.project_id !== project.project_id && item.project_id !== replacing,
        ),
      ]),
    remove: (id: string) => update((items) => items.filter((item) => item.project_id !== id)),
  };
}
