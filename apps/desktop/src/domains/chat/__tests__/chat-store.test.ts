import { flush } from "solid-js";
import { beforeEach, describe, expect, it } from "vitest";

import { setActiveProjectId } from "~/domains/project/stores/project-store";
import {
  PLAN_WORKSPACE_ID,
  missions,
  setActiveWorkspaceId,
} from "~/domains/workspace/stores/workspace-store";

import { resetChat, sendMessage, thread } from "../stores/chat-store";

describe("chat store", () => {
  beforeEach(() => {
    resetChat();
    setActiveProjectId("sakti-code");
    setActiveWorkspaceId(PLAN_WORKSPACE_ID);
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

    const [mission] = missions();
    setActiveWorkspaceId(mission.id);
    flush();

    const missionThread = thread();
    expect(missionThread.at(-1)?.content).not.toBe("For the Plan workspace");

    setActiveWorkspaceId(PLAN_WORKSPACE_ID);
    flush();

    const planThread = thread();
    expect(planThread.at(-1)?.content).toBe("For the Plan workspace");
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
