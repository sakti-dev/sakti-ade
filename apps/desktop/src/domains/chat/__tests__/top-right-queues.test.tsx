import { fireEvent, render, waitFor } from "@solidjs/testing-library";
import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("~/shared/lib/server-api", async (importOriginal) => {
  const actual = await importOriginal<typeof import("~/shared/lib/server-api")>();
  return {
    ...actual,
    fetchWorkspaceTerminals: async (workspaceId: string) => ({
      terminals: [
        {
          cols: 80,
          createdAt: 1,
          cwd: "/tmp/sakti",
          id: `script:${workspaceId}:typecheck`,
          kind: "script",
          name: "typecheck",
          rows: 24,
          scrollback: "",
          status: "exited",
          workspaceId,
        },
      ],
      workspaceId,
    }),
  };
});

import { TopRightQueues } from "../components/top-right-queues";
import {
  activeTerminalIdFor,
  isTerminalDrawerOpen,
  resetTerminalStore,
} from "~/domains/terminal/stores/terminal-store";

import {
  enqueuePermission,
  enqueueScriptToast,
  resetNotificationQueues,
  setInterrupted,
} from "../stores/notification-queue-store";

describe("TopRightQueues", () => {
  beforeEach(() => {
    resetNotificationQueues();
  });

  it("renders background permission requests with Approve, Deny, and Open Mission actions", () => {
    const onPermissionReply = vi.fn();
    const onOpenMission = vi.fn();

    enqueuePermission({
      approveOptionId: "allow",
      denyOptionId: "deny",
      id: "perm-1",
      missionName: "feat/auth",
      title: "Run npm test",
      toolCallId: "tc-1",
      workspaceId: "ws-1",
    });

    const { getByText, queryByText } = render(() => (
      <TopRightQueues
        onOpenMission={onOpenMission}
        onPermissionReply={onPermissionReply}
        onResumeAll={vi.fn()}
      />
    ));

    expect(getByText("feat/auth")).toBeTruthy();
    expect(getByText("Run npm test")).toBeTruthy();

    fireEvent.click(getByText("Open Mission"));
    expect(onOpenMission).toHaveBeenCalledWith("ws-1");

    fireEvent.click(getByText("Approve"));
    expect(onPermissionReply).toHaveBeenCalledWith(
      expect.objectContaining({ id: "perm-1" }),
      "allow"
    );
    expect(queryByText("Run npm test")).toBeNull();
  });

  it("surfaces interrupted missions toast and resumes all in parallel on Resume All", async () => {
    const onResumeAll = vi.fn();

    setInterrupted([
      { turnId: "t-1", workspaceId: "ws-1" },
      { turnId: "t-2", workspaceId: "ws-2" },
    ]);

    const { getByText, queryByTestId } = render(() => (
      <TopRightQueues
        onOpenMission={vi.fn()}
        onPermissionReply={vi.fn()}
        onResumeAll={onResumeAll}
      />
    ));

    expect(getByText("2 missions were interrupted")).toBeTruthy();

    fireEvent.click(getByText("Resume All"));
    expect(onResumeAll).toHaveBeenCalledWith([
      { turnId: "t-1", workspaceId: "ws-1" },
      { turnId: "t-2", workspaceId: "ws-2" },
    ]);
    expect(queryByTestId("resume-all-toast")).toBeNull();
  });

  it("renders permission card reactively when enqueued AFTER mount", () => {
    const { getByText } = render(() => (
      <TopRightQueues
        onOpenMission={vi.fn()}
        onPermissionReply={vi.fn()}
        onResumeAll={vi.fn()}
      />
    ));

    enqueuePermission({
      approveOptionId: "allow_once",
      denyOptionId: "reject_once",
      id: "perm-after",
      missionName: "sakti-code:plan",
      title: "bash: ls /repo",
      toolCallId: "tc-after",
      workspaceId: "sakti-code:plan",
    });

    expect(getByText("bash: ls /repo")).toBeTruthy();
    expect(getByText("Approve")).toBeTruthy();
  });

  it("renders script pass/fail toasts and opens the failed terminal on View Output", async () => {
    const onOpenMission = vi.fn();

    enqueueScriptToast({
      durationMs: 2400,
      exitCode: 0,
      scriptName: "check",
      workspaceId: "ws-1",
    });
    enqueueScriptToast({
      durationMs: 1200,
      exitCode: 1,
      scriptName: "typecheck",
      workspaceId: "ws-1",
    });

    const { getByTestId, getByText } = render(() => (
      <TopRightQueues
        onOpenMission={onOpenMission}
        onPermissionReply={vi.fn()}
        onResumeAll={vi.fn()}
      />
    ));

    expect(getByTestId("script-toast-check").textContent).toContain("passed");
    expect(getByTestId("script-toast-check").textContent).toContain("2.4s");
    expect(getByTestId("script-toast-typecheck").textContent).toContain(
      "failed (Exit 1)"
    );

    fireEvent.click(getByText("View Output"));
    expect(onOpenMission).toHaveBeenCalledWith("ws-1");
    await waitFor(() => {
      expect(isTerminalDrawerOpen("ws-1")).toBe(true);
    });
    expect(activeTerminalIdFor("ws-1")).toBe("script:ws-1:typecheck");
    resetTerminalStore();
  });
});
