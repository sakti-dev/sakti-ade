import { cleanup, effect, resource, signal } from "nsh";
import type { Project } from "~/domains/project/projects-api";
import { hostOrigin } from "~/shared/host/host-connection";
import { checkoutChanges } from "./mission-git/changes";

async function request(id: string, route: string, signal: AbortSignal) {
  const response = await fetch(hostOrigin + "/v1/projects/" + id + "/" + route, {
    cache: "no-store",
    redirect: "error",
    signal: AbortSignal.any([signal, AbortSignal.timeout(12000)]),
  });
  if (!response.ok) {
    throw new Error(
      response.status === 422
        ? "This file is unavailable as a text preview."
        : "Could not read this Project checkout.",
    );
  }
  return response.json();
}

export function useProjectRepository(
  project: () => Project | undefined,
  fileVisible: () => boolean,
  gitVisible: () => boolean,
) {
  const id = () => project()?.project_id;
  const listing = resource(
    () => (fileVisible() ? id() : undefined),
    async (id, { signal }) => {
      const value = await request(id, "files", signal);
      if (
        !Array.isArray(value?.paths) ||
        !value.paths.every((path: unknown) => typeof path === "string") ||
        typeof value.incomplete !== "boolean"
      ) {
        throw new Error("Invalid Project files");
      }
      return { id, paths: value.paths as string[], incomplete: value.incomplete as boolean };
    },
  );
  const git = resource(
    () => (gitVisible() ? id() : undefined),
    async (id, { signal }) => ({ id, result: checkoutChanges(await request(id, "git", signal)) }),
  );
  const openError = signal<{ id: string; message: string } | null>(null);
  let pending: AbortController | undefined;
  effect(() => {
    id();
    fileVisible();
    pending?.abort();
  });
  effect(() => {
    const projectId = id();
    if (!gitVisible() || !projectId) return;
    const timer = setInterval(() => {
      if (!git.loading()) git.refetch();
    }, 4000);
    return () => clearInterval(timer);
  });
  cleanup(() => pending?.abort());

  const files = () => {
    const value = listing();
    return value?.id === id() ? value : undefined;
  };
  const changes = () => {
    const value = git();
    return value?.id === id() ? value?.result : undefined;
  };
  return {
    paths: () => files()?.paths ?? [],
    incomplete: () => files()?.incomplete ?? false,
    fileNotice: () =>
      !id()
        ? "Open a Project to browse files."
        : listing.state() === "errored"
          ? "Could not load Project files."
          : files()
            ? null
            : "Loading Project files…",
    openError: () => {
      const value = openError();
      return value?.id === id() ? value?.message : null;
    },
    changes,
    gitNotice: () =>
      !id()
        ? "Open a Project to see changes."
        : git.state() === "errored"
          ? "Could not load the latest Project changes."
          : changes()
            ? null
            : "Loading Project changes…",
    async read(path: string) {
      const selected = project();
      if (!selected) return;
      pending?.abort();
      const controller = new AbortController();
      pending = controller;
      openError.set(null);
      try {
        const file = await request(
          selected.project_id,
          "files?path=" + encodeURIComponent(path),
          controller.signal,
        );
        if (typeof file?.source !== "string") throw new Error("Could not read this file.");
        if (!controller.signal.aborted && id() === selected.project_id) {
          return { project: selected, file: { path, source: file.source } };
        }
      } catch (error) {
        if (!controller.signal.aborted && id() === selected.project_id) {
          openError.set({
            id: selected.project_id,
            message: error instanceof Error ? error.message : "Could not read this file.",
          });
        }
      }
    },
  };
}
