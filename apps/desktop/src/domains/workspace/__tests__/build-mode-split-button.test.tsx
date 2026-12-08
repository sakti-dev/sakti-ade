import { fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { BuildModeSplitButton } from "../components/build-mode-split-button";

const runMissionActionMock = vi.hoisted(() => vi.fn());

vi.mock(import("~/shared/lib/server-api"), () => ({
  fetchWorkspaceBranches: () => Promise.resolve({ branches: [], currentBranch: "main" }),
  runMissionAction: (...args: unknown[]) => runMissionActionMock(...args),
}));

const missionId = "sakti-code:timeline-divider";

const approveBuildWith = async (mode: string): Promise<void> => {
  await waitFor(() => {
    expect(runMissionActionMock).toHaveBeenCalledWith(missionId, "approve-build", { mode });
  });
};

describe(BuildModeSplitButton, () => {
  beforeEach(() => {
    runMissionActionMock.mockReset();
    runMissionActionMock.mockResolvedValue({ conflict: null, error: null, mission: null });
  });

  it("submits the default seq mode", async () => {
    render(() => <BuildModeSplitButton missionId={missionId} />);

    await fireEvent.click(screen.getByRole("button", { name: /Approve & Build/ }));

    await approveBuildWith("seq");
  });

  it("honors a valid initialMode instead of defaulting to seq", async () => {
    render(() => <BuildModeSplitButton initialMode="max" missionId={missionId} />);

    await fireEvent.click(screen.getByRole("button", { name: /Max Parallel/ }));

    await approveBuildWith("max");
  });

  it("selects dag from the mode menu and submits it", async () => {
    render(() => <BuildModeSplitButton missionId={missionId} />);

    await fireEvent.click(screen.getByRole("button", { name: "Choose build execution mode" }));
    const dagItem = await screen.findByRole("menuitemradio", {
      name: /Parallel · Wait for Unblocked/,
    });
    expect(dagItem.getAttribute("aria-disabled")).not.toBe("true");

    await fireEvent.click(dagItem);
    await fireEvent.click(screen.getByRole("button", { name: /Parallel · DAG/ }));

    await approveBuildWith("dag");
  });

  it("selects max from the mode menu and submits it", async () => {
    render(() => <BuildModeSplitButton missionId={missionId} />);

    await fireEvent.click(screen.getByRole("button", { name: "Choose build execution mode" }));
    const maxItem = await screen.findByRole("menuitemradio", {
      name: /Max Parallel · Contract-First/,
    });
    expect(maxItem.getAttribute("aria-disabled")).not.toBe("true");

    await fireEvent.click(maxItem);
    await fireEvent.click(screen.getByRole("button", { name: /Max Parallel/ }));

    await approveBuildWith("max");
  });
});
