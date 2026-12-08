import { describe, expect, it } from "vitest";

import { stripSystemProgressUpdate } from "../lib/strip-progress-update";

const DIGEST = `<system_progress_update note="Background progress report from completed Missions — NOT a user request.">
  <mission id="sakti-code:project-onboarding" name="Project Onboarding" workflow="onboarding" outcome="done">
    Summary: Set up AGENTS.md and .agents/scripts.json.
  </mission>
</system_progress_update>`;

describe(stripSystemProgressUpdate, () => {
  it("returns plain user text untouched", () => {
    expect(stripSystemProgressUpdate("Let's plan the auth service")).toBe(
      "Let's plan the auth service",
    );
  });

  it("strips a leading digest plus its Current user message framing", () => {
    const outbound = `${DIGEST}\n\nCurrent user message:\nLet's plan the auth service`;

    expect(stripSystemProgressUpdate(outbound)).toBe("Let's plan the auth service");
  });

  it("strips a leading digest that has no user framing", () => {
    expect(stripSystemProgressUpdate(`${DIGEST}\n\nDo the thing`)).toBe("Do the thing");
  });

  it("strips a digest preceded by whitespace", () => {
    expect(stripSystemProgressUpdate(`\n  ${DIGEST}\nCurrent user message: hi`)).toBe("hi");
  });

  it("strips multiple stacked digests", () => {
    expect(stripSystemProgressUpdate(`${DIGEST}\n${DIGEST}\nCurrent user message: hi`)).toBe("hi");
  });

  it("keeps a digest that merely appears mid-message", () => {
    const text = `Explain this snippet:\n${DIGEST}`;

    expect(stripSystemProgressUpdate(text)).toBe(text);
  });

  it("returns an empty string when the turn only carried a digest", () => {
    expect(stripSystemProgressUpdate(`${DIGEST}\n\nCurrent user message:\n`)).toBe("");
  });
});
