import { cleanup, keymap, signal, Storage } from "nsh";
import { uuid } from "../mission/wire";

const selectionKey = "sakti.workspace.conversation";
export type WorkspaceSection = "inbox" | "files" | "git" | "context" | "scripts";

export function useWorkspaceNavigation() {
  const settingsOpen = signal(false);
  const section = signal<WorkspaceSection>("inbox");
  const missionId = signal("");
  let selectionChanged = false;
  let disposed = false;
  let pendingWrite = Promise.resolve();

  void Storage.getItem(selectionKey)
    .then((saved) => {
      if (!disposed && !selectionChanged && uuid(saved)) missionId.set(saved);
    })
    .catch(() => {});
  cleanup(() => {
    disposed = true;
  });

  function selectMission(id: string) {
    selectionChanged = true;
    missionId.set(id);
    pendingWrite = pendingWrite.then(() => Storage.setItem(selectionKey, id)).catch(() => {});
  }

  function openMission(id: string) {
    section.set("inbox");
    selectMission(id);
  }

  const openCaptain = () => openMission("");
  keymap.bind(
    "alt+1",
    () => {
      if (!settingsOpen()) openCaptain();
    },
    { when: "always" },
  );

  return {
    missionId,
    section,
    settingsOpen,
    openMission,
    openCaptain,
    openSettings: () => settingsOpen.set(true),
    closeSettings: () => settingsOpen.set(false),
    missionMissing: (id: string) => {
      if (missionId() === id) selectMission("");
    },
  };
}
