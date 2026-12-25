---
name: blood-rewrite-wave
description: Prepare a Sakti Blood Host rewrite wave. Use when scoping Rust slices, running Blood Anything typed translation before delegation, finalizing Blood interfaces, or writing worker briefs with verified artifact paths.
---

# Prepare a Blood Host rewrite wave

Use the [port map](../../../docs/blood-rewrite/MAP.md),
[progress log](../../../docs/blood-rewrite/PROGRESS.md), and
[shared worker guidance](../../../docs/blood-rewrite/briefs/README.md).
Follow [AGENTS.md](../../../AGENTS.md) for implementation authorization,
Forge, and test layout.

## Before worker dispatch

1. **Define behavior first.** Identify the Rust reference and describe
   inputs, outputs, errors, state ownership, and the wave's acceptance
   test. Mark which decisions are shared between lanes. Keep Blood
   signatures provisional while you inspect the port candidates.
2. **Run typed translation as the integration owner.** Pick the smallest
   useful trusted Rust crate root or library manifest for each lane.
   Translate shared targets once. Use the local Blood Anything
   [typed workflow](../blood-anything/references/automation.md) and keep
   the flag `--rustc`. Check that the local driver uses Forge before
   running it. The patched adapter and its pinned nightly may only be
   installed in the integration checkout. For a lane dominated by
   transport or storage wiring with no suitable Rust candidate, write
   down what you inspected and provide a concrete fixture and first
   check in the brief.
3. **Review the translation.** Read `port.blood` and `translation.json`
   together. Identify bodies to reuse, bodies needing edits, and TODOs
   that matter to the assignment. For each reusable helper, record the
   focused check you ran. For adjustments, name the exact change. For
   TODOs, point to the Rust implementation and name the behavior and
   first test the worker should implement. Report generation counts,
   compiler checks, and runtime comparisons as separate results.
4. **Finalize interfaces and prepare the starter in place.** Use the
   behavior contract to choose Blood types, ownership, services, and
   errors. When implementation is authorized, put relevant generated or
   adapted code in the module the worker will edit. Adapt namespaces
   and shared types, and mark remaining work where it belongs. When
   the translator emits no useful body, provide a small handwritten
   starter, such as a working service layer or a disposable fixture
   that covers the first useful case. Check the shared package with
   `blood check` and record the starter's focused test results separately.
5. **Write the brief before dispatch.** For each starter function, name
   what to keep, what to change, and what first check proves it. For
   incomplete behavior, give the exact Rust source and expected result.
   Put the brief under
   `docs/blood-rewrite/briefs/<wave>/`. Send a short prompt that names
   the brief. Follow the user's concurrency limit and the provider's
   retry delay. Dispatch when authorized.

## List artifacts near the top of each brief

Use a table with **Artifact** and **What to use**. Include actual paths,
the relevant function or line, and the instruction for that artifact.

| Artifact | What to use |
| --- | --- |
| Shared Blood interface | Service or type the worker implements. |
| Starter in the target module | Exact function to keep, adjust, or implement, plus its check. |
| Translation report | Relevant TODOs and why the translator skipped them. |
| Rust source and focused tests | Behavior for manual work, expected failures, and the first runnable check. |

Use repository-relative paths for files in the worker's checkout. Keep
raw generated packages and reports in scratch. For a shared
checkout, an ignored repository-local scratch directory such as
`.scratch/blood-rewrite/<wave>/` keeps artifacts addressable. For a
separate checkout or machine, place the needed subset where the worker
can read it before dispatch. Verify the paths from the assigned
checkout. List only relevant artifacts and keep reports for shared
targets at a single location.

Record the source revision, translation command, check results, and
decisions in the wave brief or a linked note under its directory. Put
the next action and open gaps there too. After compaction, reopen those
files and check that the artifacts still exist before repeating the
translation. Rebuild from the recorded input if scratch is gone.

At handoff, ask what code was reused and passed tests, which step needed
the most iteration, what unblocked it, and what would have helped at the
start. Use observed examples and include elapsed time only if measured.
In a shared checkout, send diagnostics back to the lane owner while they
are editing. Re-run the focused checks after the final handoff so the
result covers the exact files being integrated.
Follow the
[blood-rewrite-e2e skill](../blood-rewrite-e2e/SKILL.md) for the combined
verification after integration.

## Refine after a wave

When closing a wave, review worker handoffs and user feedback. Use
observed evidence such as when the translation arrived, which bodies
were reused and passed tests, artifact paths that workers could open,
interface changes after dispatch, and rate-limit responses. If a lesson
changes how to prepare future waves, revise the relevant step in this
skill before handing back. Keep wave-specific results and open items in
the brief or progress log. Record guesses as hypotheses in the brief.
Keep the skill as-is when the guidance already fits, and check changed
commands and links when you revise it.
