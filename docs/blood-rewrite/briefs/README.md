# Blood Host worker briefs

Read [AGENTS.md](../../../AGENTS.md), the interfaces linked from your batch, and your
assigned brief. Source paths in these briefs are relative to the repository
root. The integration owner owns shared interfaces, package manifests and
lockfiles, transport entry points, and the combined end-to-end run. Report
required changes to those files with the reason and exact dependency or
interface change. Edit only the paths assigned in your brief.

## Batches

- [Project Onboarding](onboarding/README.md)
- [Mission foundation and managed Onboarding](mission-foundation/README.md)
- [Code Mode workspace and Specify](specify/README.md)
- [First Build and Work Slice](build/README.md)
- [Multi-Project delivery](multi-project/README.md)

### Project → Plan → agent
[Project → Plan interfaces](../INTERFACES.md)

- [Storage and recovery](project-plan/storage.md)
- [Plan and conversation journal](project-plan/plan.md)
- [Agent adapter](project-plan/agent.md)
- [Project and UI contract](project-plan/project-ui.md)

## Iterate against the compiler

**Make a small, reversible edit, run it, and use the result to decide what
to do next.** A first draft may fail to compile or fail a test. That is
expected in your assigned files or a temporary probe.

1. **Read enough to choose the first check.** Batch the brief, shared
   interface, and the relevant files from its artifact list. Pick one
   behavior you can observe through the module interface and identify its
   expected result. Once you know the input, expected result, and file you
   own, start writing. Read further when a concrete question comes up.
2. **Write the smallest version that can answer the question.** For a
   behavioral change, write one focused test and enough code to exercise it.
   For an uncertain language construct or library call, write a minimal
   Blood probe with actual values. A probe can live in a temporary package
   and be discarded once it answers the question.
3. **Run the cheapest check that answers the question.** Use `blood check`
   for an uncertain type, capability, or ownership rule. Use
   `blood test path/to/your_tests.blood` for behavior. In a shared checkout,
   follow the build guidance below and run the focused check in a temporary
   package when necessary. Use the same compiler and dependency pins as the
   project.
4. **Make the next edit from evidence.** Fix the first actionable compiler
   error or failed assertion and rerun the same check. Read the specific
   signature or original test if the result is unclear. Once it passes,
   move on to the next behavior. Save the full test run for integration.

Examples from this batch:

- **SQLite:** To check parameter binding, insert one turn into a disposable
  database and read it back. Once that works, add the case where an existing
  request ID returns its saved turn. Check transaction and replay behavior
  as you add each operation.
- **Plan:** Use a fake Store and Agent Adapter to submit one valid request.
  Check that it launches once. Then submit the same request again and check
  that it returns the saved turn with no second launch.
- **Agent adapter:** Send one prompt to a fake ACP process and assert that
  its text delta reaches the adapter output. Then add malformed output and
  verify cleanup. If you are unsure how a process API handles partial
  reads, exercise that call with a tiny local fixture first.
- **Project selection:** Start with two Projects in a fixture and verify
  that the returned scope follows canonical ID order. Add unknown IDs and
  an empty selection after the first case passes.

If a test exposes a problem outside your assigned paths, continue with a
local fake or probe when you can. Report the exact file or interface that
needs an integration change, with the failing command and the smallest
reproduction. Label any branch of behavior you could only inspect or
draft as unverified in the handoff.

## Use the brief's translation artifacts

The integration owner runs `ba.py translate … --rustc` on suitable Rust
inputs before dispatch, reviews the output, finalizes the shared Blood
interfaces, and puts starter code in each target module. See the
[wave preparation skill](../../../.agents/skills/blood-rewrite-wave/SKILL.md).

Start with the paths and functions listed in your brief. Reuse helpers
marked for reuse, apply the listed adjustments, and verify them against
the shared interface. Use the Rust reference and first check in the brief
for each assigned TODO. If an artifact is missing or unusable, report the
path and continue from the Rust reference where possible. A fresh
translation is optional when it answers a concrete question.

Use `blood guide` and the pinned compiler for syntax checks. Use Blood
Anything's `record`, `diff`, and `gate` for a deterministic adapter when
they add coverage. Reuse the [Iroh parity harness](../../../apps/host-blood/tests/projects_parity.py)
and Rust tests for behavior they already cover. Keep generated packages
and temporary fixtures outside tracked source.

## Build and handoff

Run in the pinned Nix shell. Build and test Rust with Forge. Limit Rust to
two build jobs and two test jobs, and coordinate one compilation or test
runner per checkout. When other workers are editing or testing in the shared
checkout, use a temporary Blood package with the pinned dependencies and the
minimum source needed for your focused check. The integration owner runs
the full combined checks once the patches are ready.
Use Blood 0.0.23, keep searches scoped to the repository or pinned package
source, and avoid broad `/nix/store` scans. Keep fixtures separate from real
Host data and provider credentials.

Return the paths changed, behavior implemented, exact checks run and their
results, remaining gaps, and any integration decisions needed.

Include a short starter and translation retrospective. Name the artifact
and any reused bodies that passed tests. Identify the step with the most
iteration, the blocker and its fix, and what the starter or brief could have
provided earlier. Report elapsed time only when measured. If you reran
the translator, include the input, command, and generated and TODO counts.
If the output served only as reference or was skipped, state why.

The integration owner runs worker dispatch. The whole slice has at most
four workers.

## Short dispatch prompt

> Read `docs/blood-rewrite/briefs/README.md` and
> `docs/blood-rewrite/briefs/<wave>/<assignment>.md` in the checkout. Implement
> the smallest checkable slice first, validate it with Blood, then iterate.
> Report the handoff.
