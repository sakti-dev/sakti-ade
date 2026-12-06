import { flush } from "solid-js";
import { beforeEach, describe, expect, it } from "vitest";

import { setActiveProjectId } from "~/domains/project/stores/project-store";
import {
  addMission,
  missions,
  planWorkspaceIdFor,
  resetWorkspaces,
  setActiveWorkspaceId,
} from "~/domains/workspace/stores/workspace-store";

import { resetChat, sendMessage, thread } from "../stores/chat-store";

describe("chat store", () => {
  beforeEach(() => {
    resetChat();
    resetWorkspaces();
    setActiveProjectId("sakti-code");
    setActiveWorkspaceId(planWorkspaceIdFor("sakti-code"));
    // Solid 2 commits store updates on a microtask; flush so reads see them.
    flush();
  });

  it("seeds every workspace with the example conversation", () => {
    const seeded = thread();

    expect(seeded.length).toBeGreaterThan(0);
    expect(seeded.at(0)?.role).toBe("user");
    expect(seeded.at(-1)?.role).toBe("agent");
  });

  it("appends a sent message to the active workspace thread", () => {
    const before = thread().length;

    sendMessage("Hello from the Plan workspace");

    const after = thread();
    expect(after).toHaveLength(before + 1);
    expect(after.at(-1)).toMatchObject({
      role: "user",
      content: "Hello from the Plan workspace",
    });
  });

  it("ignores empty or whitespace-only messages", () => {
    const before = thread().length;

    sendMessage("   ");

    expect(thread()).toHaveLength(before);
  });

  it("keeps threads scoped per workspace", () => {
    sendMessage("For the Plan workspace");

    const mission = {
      approval: null,
      branch: "wt/test",
      id: "sakti-code:mission-test",
      name: "Test mission",
      phase: "specify" as const,
      reviewRound: 0,
      specSummary: null,
      status: "todo" as const,
    };
    addMission(mission);
    flush();

    const missionThread = thread();
    expect(missionThread.at(-1)?.content).not.toBe("For the Plan workspace");

    setActiveWorkspaceId(planWorkspaceIdFor("sakti-code"));
    flush();

    const planThread = thread();
    expect(planThread.at(-1)?.content).toBe("For the Plan workspace");
    expect(missions().some((m) => m.id === mission.id)).toBeTruthy();
  });

  it("keeps threads scoped per project", () => {
    sendMessage("Only in sakti-code");

    setActiveProjectId("api-gateway");
    flush();

    const otherProjectThread = thread();
    expect(
      otherProjectThread.some(
        (message) => message.content === "Only in sakti-code"
      )
    ).toBeFalsy();
  });
});
