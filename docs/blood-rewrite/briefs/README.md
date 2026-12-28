# Blood Host worker briefs

Read [AGENTS.md](../../../AGENTS.md), the interfaces linked from your batch, and your
assigned brief. Source paths in these briefs are relative to the repository
root. The integration owner owns shared interfaces, package manifests and
lockfiles, and transport entry points. Report
required changes to those files with the reason and exact dependency or
interface change. Edit only the implementation paths assigned in your brief.

The integration owner writes tests and fixtures and personally runs all
builds, focused checks, tests, parity comparisons, and headless E2E.
Treat any check commands or fixture paths in your brief as acceptance
references for the integration owner.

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

## Work in small edits

1. Read the brief, shared interface, and relevant source. Identify the
   input and expected result for the first behavior, then start editing.
2. Start from the named function in the target module and make the smallest
   reversible edit that implements that behavior. Consult the pinned Blood
   guide and nearby call sites for language or library questions.
3. Flag uncertain behavior or cases the integration owner should exercise.
   If the owner sends a diagnostic, use it to make the next focused edit.

## Use the brief's translation artifacts

Before dispatch, the integration owner tries paint2blood on standalone
helpers or `ba.py translate … --rustc` on typed Rust slices, reviews the
output, and places a generated or handwritten implementation draft in
each assigned target module. You should see it in Git changes. See the
[wave preparation skill](../../../.agents/skills/blood-rewrite-wave/SKILL.md).

Start with the paths and functions listed in your brief. Reuse helpers
marked for reuse, apply the listed adjustments, and follow
the shared interface. Use the Rust reference and expected behavior in the brief
for each assigned TODO. If an artifact is missing or unusable, report the
path and continue from the Rust reference where possible. A fresh
translation is optional when it answers a concrete question.

Use `blood guide` as a language reference and consult existing Rust tests
for the behavior they cover. Keep generated packages outside tracked source.

## Run Python scripts

Start at the repository root (`cd "$(git rev-parse --show-toplevel)"`).
The default Nix development shell provides `python3`. Prefix one-off
commands with `nix develop -c`, then pass the script path and its arguments
to `python3`. Use `-B` before the script path to keep bytecode caches out of
the checkout.

```sh
nix develop -c python3 --version
nix develop -c python3 -B .agents/skills/blood-anything/scripts/ba.py translate --help
nix develop -c python3 -B apps/host-blood/tests/iroh_peers.py --help
```

For repeated commands, run `nix develop` once from the root and use the
same `python3 -B …` commands inside that shell. If `python3` is missing in
your current shell, run the first command above to verify the pinned
environment. If Python reports `can't open file`, check your working
directory and the script path before retrying.

Use the inputs and output directory in your brief for translation. The
integration owner runs the headless harness with disposable data.

## Implementation handoff

Use the Blood version from the pinned Nix shell. Keep searches scoped to the
repository or pinned package source, and avoid broad `/nix/store` scans.

Use the assigned brief's full outcome as your implementation scope. The
starter is the first edit. Continue through the other assigned behaviors,
including grant and dispatch wiring where the brief calls for it.

Account for each acceptance behavior in your handoff. Name the changed
paths and live entry point that implement it, or state the exact blocker.
Flag shared integration changes and scenarios the integration owner should
check.

Include a short starter and translation retrospective. Name the artifact
and any bodies you reused. Identify the step with the most
iteration, the blocker and its fix, and what the starter or brief could have
provided earlier. Report elapsed time only when measured. If you reran
the translator, include the input, command, and generated and TODO counts.
If the output served only as reference or was skipped, state why.

The integration owner assigns one worker to each top-level MAP checkbox,
with at most four workers across independent checkboxes. A brief may have
several implementation sections under that one assignment.

## Short dispatch prompt

> Read `docs/blood-rewrite/briefs/README.md` and
> `docs/blood-rewrite/briefs/<wave>/<assignment>.md` in the checkout. Implement
> the assigned code and report the handoff. The integration owner writes
> tests and fixtures and runs all builds, checks, and E2E.
