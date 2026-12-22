import { cleanup, effect, signal, untracked } from "nsh";
import { getMissionDetail } from "~/domains/mission/api";
import { getBuild } from "~/domains/mission/build/api";
import { hostOrigin } from "~/shared/host/host-connection";

async function request(mission: string, project: string, signal: AbortSignal, path?: string) {
  const route = "/v1/missions/" + mission + "/projects/" + project + "/files";
  const response = await fetch(
    hostOrigin + route + (path ? "?path=" + encodeURIComponent(path) : ""),
    {
      cache: "no-store",
      redirect: "error",
      signal: AbortSignal.any([signal, AbortSignal.timeout(12000)]),
    },
  );
  if (!response.ok)
    throw new Error(
      response.status === 422
        ? "This file is unavailable as a text preview."
        : "Could not read this worktree.",
    );
  return response.json();
}

export function useMissionWorktreeFiles(missionId: () => string | null, visible: () => boolean) {
  const membership = signal<{
    mission: string;
    onboarding?: boolean;
    projects: { id: string; name: string; ready: boolean; problem: boolean }[];
  } | null>(null);
  const membershipError = signal<string | null>(null);
  const selections = signal<Record<string, string>>({});
  const listing = signal<{
    key: string;
    paths: string[];
    incomplete: boolean;
    error?: string;
  } | null>(null);
  const openError = signal<{ key: string; message: string } | null>(null);
  const projects = () => {
    const current = membership();
    return current?.mission === missionId() ? (current?.projects ?? []) : [];
  };
  const currentProject = () => {
    const project = selections()[missionId() ?? ""];
    return (
      projects().find(({ id }) => id === project) ??
      projects().find(({ ready }) => ready) ??
      projects()[0]
    );
  };
  const key = () =>
    missionId() && currentProject() ? missionId() + ":" + currentProject()?.id : "";
  const index = () => {
    const current = listing();
    return current?.key === key() ? current : null;
  };
  let metadata: AbortController | undefined;
  let fileIndex: AbortController | undefined;
  let fileRequest: AbortController | undefined;

  effect(() => {
    const id = missionId();
    const shown = visible();
    metadata?.abort();
    untracked(() => membershipError.set(null));
    if (!id || !shown) return;
    const controller = new AbortController();
    metadata = controller;
    void (async () => {
      try {
        const mission = await getMissionDetail(id, controller.signal);
        if (controller.signal.aborted) return;
        if ("project" in mission) {
          membership.set({
            mission: id,
            onboarding: true,
            projects: [
              {
                id: mission.project.project_id,
                name: mission.project.name,
                ready: mission.phase === "onboarding",
                problem: false,
              },
            ],
          });
          return;
        }
        const build = await getBuild(id, controller.signal);
        if (controller.signal.aborted) return;
        membership.set({
          mission: id,
          projects: mission.projects.map((project) => {
            const member = build?.projects.find(
              ({ project_id }) => project_id === project.project_id,
            );
            return {
              id: project.project_id,
              name: project.name,
              ready: member?.status === "ready",
              problem: member?.status === "failed" || member?.status === "needs_attention",
            };
          }),
        });
      } catch {
        if (!controller.signal.aborted) {
          membership.set(null);
          membershipError.set("Could not load Mission worktrees.");
        }
      }
    })();
  });

  effect(() => {
    const id = missionId();
    const shown = visible();
    const project = currentProject();
    const scope = key();
    fileIndex?.abort();
    fileRequest?.abort();
    untracked(() => {
      listing.set(null);
      openError.set(null);
    });
    if (!id || !shown || !project?.ready) return;
    const controller = new AbortController();
    fileIndex = controller;
    void (async () => {
      try {
        const result = await request(id, project.id, controller.signal);
        if (
          !Array.isArray(result?.paths) ||
          !result.paths.every((path: unknown) => typeof path === "string") ||
          typeof result.incomplete !== "boolean"
        )
          throw new Error();
        if (!controller.signal.aborted) {
          listing.set({ key: scope, paths: result.paths, incomplete: result.incomplete });
        }
      } catch {
        if (!controller.signal.aborted) {
          listing.set({
            key: scope,
            paths: [],
            incomplete: false,
            error: "Could not read this worktree.",
          });
        }
      }
    })();
  });

  cleanup(() => {
    metadata?.abort();
    fileIndex?.abort();
    fileRequest?.abort();
  });

  return {
    projects,
    currentProject,
    key,
    selectProject: (id: string) => {
      const mission = missionId();
      if (mission) selections.set({ ...selections(), [mission]: id });
    },
    paths: () => index()?.paths ?? [],
    incomplete: () => index()?.incomplete ?? false,
    notice: () => {
      const project = currentProject();
      if (membershipError()) return membershipError();
      if (!project) return "Loading Mission worktrees…";
      if (project.problem) return "This project’s worktree needs attention.";
      if (!project.ready)
        return membership()?.onboarding
          ? "The onboarding draft is closed."
          : "This project’s worktree has not been prepared.";
      return index() ? (index()?.error ?? null) : "Loading worktree files…";
    },
    openError: () => {
      const error = openError();
      return error?.key === key() ? error.message : null;
    },
    async read(path: string) {
      const mission = missionId();
      const project = currentProject();
      const scope = key();
      if (!mission || !project?.ready) return;
      fileRequest?.abort();
      const controller = new AbortController();
      fileRequest = controller;
      openError.set(null);
      try {
        const file = await request(mission, project.id, controller.signal, path);
        if (typeof file?.source !== "string") throw new Error("Could not read this file.");
        if (!controller.signal.aborted && key() === scope) {
          return { mission, project, file: { path, source: file.source } };
        }
      } catch (error) {
        if (!controller.signal.aborted && key() === scope) {
          openError.set({
            key: scope,
            message: error instanceof Error ? error.message : "Could not read this file.",
          });
        }
      }
    },
  };
}
