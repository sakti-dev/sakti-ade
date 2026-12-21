import { expect, open, test } from "nsh/test";
import { deliveryLabel, reasonLabel, transitionLabel } from "../continuity-labels";

test("delivery labels do not infer why old or native turns were rendered", () => {
  expect(deliveryLabel()).toBe(undefined);
  expect(deliveryLabel("future")).toBe(undefined);
  expect(reasonLabel("native", "compaction_event")).toBe(undefined);
  expect(reasonLabel("fallback_refresh", "something-new")).toBe(undefined);
  expect(reasonLabel("fallback_refresh", "context_drop")).toBe(
    "Reported context occupancy dropped",
  );
  expect(transitionLabel("replacement")).toBe("Replacement");
});

test("Inspector shows the selected turn's refresh and its actual rendered prompt separately", async () => {
  const origin = "http://127.0.0.1:47735";
  const request = "c7a6a005-5845-402c-9794-b52c730022ea";
  const app = await open("../../../App.tsx", {
    width: 1120,
    height: 850,
    platform: "linux",
    reducedMotion: true,
    network: {
      [origin + "/v1/health"]: { body: { protocol_version: 1, status: "ok" } },
      [origin + "/v1/projects"]: { body: { projects: [] } },
      [origin + "/v1/missions?view=board&limit=100"]: { body: { cards: [], next_cursor: null } },
      [origin + "/v1/plan"]: {
        body: {
          turns: [
            {
              request_id: request,
              status: "completed",
              user_text: "Which project?",
              assistant_text: "API.",
              error_code: null,
            },
          ],
        },
      },
      [origin + "/v1/conversation-context/" + request]: {
        body: {
          operation_id: request,
          prepared_input: {
            captured_ms: 123_456,
            selection: { agent_id: "mistral-vibe", model: null, options: {} },
            effective_model: null,
            host_instructions: "Read only this workspace.",
            adapter_input: { text: "actual-runtime-envelope" },
            usage: null,
            instruction_delivery: "fallback_refresh",
            instruction_refresh_reason: "compaction_event",
            session_transition: "continued",
          },
          transcript: null,
          sakti_tool_calls: [],
          next_after_tool: null,
        },
      },
    },
  });
  await app.type("id:plan-message", "draft");
  await app.press("label:Context usage");
  await app.press("View details");
  await app.waitFor("Provider reported compaction");
  await app.waitFor("Continued");
  await app.press("label:Prompt breakdown >> label:User");
  expect(app.texts().some((s) => s.includes("Which project?"))).toBe(true);
  await app.press("label:Runtime input and tools");
  await app.waitFor("label:Instruction delivery");
  await app.press("label:Instruction delivery");
  await app.waitFor("Session: Continued");
  await app.press("label:Prepared runtime input");
  expect(app.texts().some((s) => s.includes("actual-runtime-envelope"))).toBe(true);
  await app.press("Back to chat");
  expect(app.value("id:plan-message")).toBe("draft");
});
