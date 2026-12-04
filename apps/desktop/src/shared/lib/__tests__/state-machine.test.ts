import { describe, expect, it } from "vitest";

import { createMachine } from "../state-machine";

type MissionState = "running" | "review" | "archived";
type MissionEvent =
  | { type: "COMPLETE" }
  | { type: "ARCHIVE"; reason: string }
  | { type: "REOPEN" };

const createMissionMachine = () =>
  createMachine<MissionState, { reason?: string }, MissionEvent>({
    initial: "running",
    initialValue: {},
    states: {
      running: {
        on: {
          COMPLETE: () => "review",
          ARCHIVE: (event) => ({
            state: "archived",
            value: { reason: event.reason },
          }),
        },
      },
      review: {
        on: {
          ARCHIVE: (event) => ({
            state: "archived",
            value: { reason: event.reason },
          }),
        },
      },
      archived: {
        on: {
          REOPEN: () => ({ state: "running", value: {} }),
        },
      },
    },
  });

describe(createMachine, () => {
  it("starts in the initial state and value", () => {
    const machine = createMissionMachine();
    expect(machine.state()).toBe("running");
    expect(machine.value()).toStrictEqual({});
  });

  it("transitions on valid events and updates value", () => {
    const machine = createMissionMachine();
    machine.send({ type: "COMPLETE" });
    expect(machine.state()).toBe("review");

    machine.send({ type: "ARCHIVE", reason: "merged" });
    expect(machine.state()).toBe("archived");
    expect(machine.value()).toStrictEqual({ reason: "merged" });
  });

  it("ignores events not handled in the current state", () => {
    const machine = createMissionMachine();
    machine.send({ type: "REOPEN" });
    expect(machine.state()).toBe("running");
  });

  it("resets back to initial state and value", () => {
    const machine = createMissionMachine();
    machine.send({ type: "ARCHIVE", reason: "done" });
    machine.reset();
    expect(machine.state()).toBe("running");
    expect(machine.value()).toStrictEqual({});
  });
});
