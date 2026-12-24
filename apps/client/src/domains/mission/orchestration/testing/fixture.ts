// Test-only plan set: the CSV export Mission with one preview per mode. Kept as
// TypeScript so the Client fixture owns its own bytes; the shared JSON fixture
// under tests/fixtures/protocol is published by the integration lane.
import type { AgentConfiguration, OrchestrationSubmission, PlanStep } from "../wire";

const apiProject = "33333333-3333-4333-8333-333333333333";
const desktopProject = "44444444-4444-4444-8444-444444444444";
const builder: AgentConfiguration = { agent_id: "pi", model: "deepseek-v4.1", options: {} };
const verifyAgent: AgentConfiguration = { agent_id: "codex", model: "gpt-6.2-sol", options: {} };

const todo = (id: string, title: string): PlanStep => ({ id, kind: "todo", title });
const worker = (id: string, title: string, project: string, depends: string[]): PlanStep => ({
  id,
  kind: "work_slice",
  title,
  project_id: project,
  depends_on: depends,
  agent: builder,
});
const verify = (depends: string[]): PlanStep => ({
  id: "verify",
  kind: "verify",
  title: "Verify CSV export",
  depends_on: depends,
  agent: verifyAgent,
});

export function orchestrationFixture(revision: number, turn: string): OrchestrationSubmission {
  return {
    submission_id: "77777777-7777-4777-8777-777777777777",
    revision,
    source_turn_id: turn,
    modes: {
      seq: {
        builder,
        steps: [
          todo("rules", "Build the CSV export endpoint"),
          todo("button", "Add Download CSV to Orders"),
          todo("checks", "Test download, filters, and store isolation"),
          verify(["builder"]),
        ],
      },
      dag: {
        steps: [
          worker("api", "CSV endpoint", apiProject, []),
          worker("ui", "Download button", desktopProject, ["api"]),
          worker("tests", "End-to-end tests", apiProject, ["ui"]),
          verify(["tests"]),
        ],
      },
      max: {
        steps: [
          {
            id: "freeze",
            kind: "contract_freeze",
            title: "Contract Freeze",
            project_id: apiProject,
            depends_on: [],
            agent: verifyAgent,
            summary: "Checked CSV columns, filter fields, and store scoping.",
          },
          worker("api", "CSV endpoint", apiProject, ["freeze"]),
          worker("ui", "Download button", desktopProject, ["freeze"]),
          worker("tests", "End-to-end tests", apiProject, ["api", "ui"]),
          verify(["tests"]),
        ],
      },
    },
  };
}
