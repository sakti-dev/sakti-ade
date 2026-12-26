---
name: blood-rewrite-wave
description: Prepare a Sakti Blood Host rewrite wave. Use when scoping Rust slices, running typed translation, preparing differential checks, finalizing Blood interfaces, or writing worker briefs with verified artifact paths.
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
   Link a compiling Blood example for any unfamiliar pattern the lane
   needs. For ownership changes, show where a borrowed field becomes
   an owned value. For stateful services, link a layered fake test or
   the existing SQLite transaction and error mapping. Use distinct
   names for test fakes that share a Blood namespace.
   For an Iroh route, include one full request envelope in the brief and
   exercise it at the wire seam. For a new Blood export, update the
   package's FFI symbol allowlist and verify it in a native build.
   If a native worker thread calls Blood, keep the library loaded
   through runtime shutdown and verify a clean standalone Host exit.
   Put the brief under
   `docs/blood-rewrite/briefs/<wave>/`. Send a short prompt that names
   the brief. Follow the user's concurrency limit and the provider's
   retry delay. Dispatch when authorized.

When several lanes add functions used by one entry point, keep the entry
point wiring out of the shared package until those functions bind. This
lets workers run focused checks while the other lanes are in progress.
If a lane needs an early integration check, wire its functions in a
scratch package and keep the temporary bindings there.
If a focused test cannot load because another lane is editing the
shared package, send the diagnostic to that lane and continue with a
disposable probe if useful. Include the native sources required to
link the probe's tests. Rerun the focused check in the shared checkout
once the blocking file compiles.

## Prepare differential checks for narrow slices

Use [agnogad/blood-anything](https://github.com/agnogad/blood-anything) when a
Rust reference and Blood port can expose the same deterministic behavior
through stdin, stdout, and exit status. Use `ba.py translate --rustc` for
implementation starters and the verifier CLI for comparing behavior. A
good first candidate is a pure rule or bounded projection. Keep SQLite,
Git effects, Iroh streams, and restart coverage in the existing Host tests.

1. Resolve an upstream commit and fetch it with
   `giget gh:agnogad/blood-anything#<commit> <scratch>/verifier`. The pilot
   fetched the default branch, whose manifest reported version 0.4.0.
   Build it with `nix develop -c forge build --locked --jobs 2 --manifest-path
   <scratch>/verifier/Cargo.toml`. Use the CLI directly and record the verifier
   revision, Blood version, and oracle source revision.
2. Before recording, define what both adapters accept, including whether
   inputs are prevalidated and how malformed or out-of-scope inputs are
   reported. Call the actual Rust reference and Blood implementation from
   thin adapters. Compare the same observable fields and preserve significant
   ordering. Keep adapters and fixtures in wave scratch.
3. Use `bridge <unit>` to scaffold the harness if needed. Record cases
   with `record <unit> --cases <file> --cmd '<oracle command>'`, passing
   the oracle explicitly. Add `--no-edge-cases` if the built-in inputs do
   not belong to the unit's contract. Run `build`, `diff`, and `canary`
   for the unit, then `challenge <unit> --cases <held-out-file> --shrink`.
   Run `gate <unit>` and `report <unit>` when the adapters agree on the
   gate's input domain. Use a deliberate rule change in a scratch copy
   when you need evidence that the cases catch a meaningful regression.
4. Add the adapter, case, report, and reproduction command paths to the
   worker brief. Report recorded and held-out counts separately. Investigate
   mismatches at the agreed boundary before changing implementation or
   expectations. Record gate failures as failures and explain their scope.

In the scheduler pilot, both sides agreed on 12 recorded and 96 held-out
valid DAG cases. The gate generated an unknown dependency. Rust rejected
the graph, while the Blood adapter treated it as unmet because it called
the eligibility helper after the point where the Host normally validates
the graph. A deliberately inverted prerequisite rule failed 9 of the 12
recorded cases. Use this distinction when choosing whether a future brief
tests admission or eligibility after validation.

## List artifacts near the top of each brief

Use a table with **Artifact** and **What to use**. Include actual paths,
the relevant function or line, and the instruction for that artifact.

| Artifact | What to use |
| --- | --- |
| Shared Blood interface | Service or type the worker implements. |
| Starter in the target module | Exact function to keep, adjust, or implement, plus its check. |
| Translation report | Relevant TODOs and why the translator skipped them. |
| Differential harness, when applicable | Adapter and fixture paths, input boundary, first comparison command, and result. |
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
