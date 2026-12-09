import type { ProjectWithWorkspacesDto } from "@sakti-code/server";
import { flush } from "solid-js";

import {
  connectContextRefresh,
  connectFilesRefresh,
} from "~/domains/inspector/stores/inspector-store";
import { connectScriptsRuntime, refreshScripts } from "~/domains/tabs/stores/scripts-store";
import {
  connectTerminalRuntime,
} from "~/domains/terminal/stores/terminal-store";
import {
  activeContextKey,
  setMissionOrchestrationSnapshot,
  setProjectWorkspaces,
} from "~/domains/workspace/stores/workspace-store";
import { createLogger } from "~/shared/lib/logger";
import { createProjectRequest, fetchProjects, setServerApiConfig } from "~/shared/lib/server-api";
import type { ServerApiConfig } from "~/shared/lib/server-api";
import type { WsClient } from "~/shared/lib/ws-client";

import { refreshOnboarding } from "../stores/onboarding-store";
import { setProjects, toProject } from "../stores/project-store";

const syncLogger = createLogger({ domain: "UI", module: "project-sync" });

const applyProjectDtos = (dtos: readonly ProjectWithWorkspacesDto[]): void => {
  flush(() => {
    setProjects(dtos.map(toProject));
    for (const dto of dtos) {
      setProjectWorkspaces(dto.id, dto.workspaces);
    }
  });
};

/** GET /projects → hydrate the project + workspace stores. */
export const syncProjectsFromServer = async (): Promise<boolean> => {
  const dtos = await fetchProjects();
  if (dtos === null) {
    return false;
  }
  applyProjectDtos(dtos);
  void refreshOnboarding(activeContextKey());
  return true;
};

/** Folder-picker result → POST /projects → refresh sync. */
export const addProjectFromFolder = async (
  folderPath: string,
): Promise<ProjectWithWorkspacesDto | null> => {
  const created = await createProjectRequest(folderPath);
  if (created === null) {
    return null;
  }
  syncLogger.info("project_created", { id: created.id });
  await syncProjectsFromServer();
  return created;
};

/**
 * One-time desktop runtime wiring: HTTP config for typed API calls, WS event
 * routing for script runners, Files inspector refresh ticks, initial project
 * sync, and onboarding re-checks after turns end (the agent may have just
 * onboarded the project).
 */
export const initializeDesktopRuntime = (config: ServerApiConfig, wsClient: WsClient): void => {
  setServerApiConfig(config);
  connectScriptsRuntime(wsClient);
  connectTerminalRuntime(wsClient);
  // Turn end and file-mutating tool calls invalidate the Files tree;
  // turn end and coalesced usage frames re-read the Context pane.
  connectFilesRefresh(wsClient);
  connectContextRefresh(wsClient);
  wsClient.onEvent((event) => {
    if (event.type === "turn.end") {
      const id = activeContextKey();
      void refreshOnboarding(id);
      void refreshScripts(id);
    }
    // Mission create/gate/phase/merge/archive changes land in SQLite first:
    // re-read `/projects` so the sidebar, archived list, and chat stay synced.
    if (event.type === "projects.changed") {
      void syncProjectsFromServer();
    }
    if (event.type === "mission.orchestration.updated") {
      setMissionOrchestrationSnapshot(event.snapshot);
    }
  });
  void syncProjectsFromServer();
};
