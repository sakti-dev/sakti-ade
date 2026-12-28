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

## Read the port map before choosing work

1. Read the current priority and the open checklist in `MAP.md`. An
   unchecked parent can contain verified children. Identify the exact
   operation, role, permission mode, Host entry point, and restart or
   failure case before selecting a lane. Use that inventory to group
   related gaps that share a Rust contract, production caller, or
   acceptance scenario.
2. Find that behavior in `PROGRESS.md`, the linked parity audit and prior
   briefs. Check the cited revision, current source and test assertions.
   A general green suite is evidence only for the behavior its assertions
   exercise. A baseline audit can predate more recent verification.
3. If evidence already covers the current behavior, record the link in
   `MAP.md` and close the matching checklist item. Run the existing fixture
   as a regression check when touching its dependencies. If the gap is
   evidence only, run verification yourself. Reopen implementation
   for a reproduced regression, a concrete contract difference, or a
   Rust role that still lacks the behavior.
4. In each follow-up brief, cite the completed behavior and identify the
   exact remaining difference or missing assertion. Name the test that
   closes it. If the old brief conflicts with current evidence, use the
   current evidence and update the brief before dispatch.

## Before worker dispatch

Delegate implementation only. The integration owner personally writes
or updates tests and fixtures, runs builds, focused checks, parity, and
headless E2E, and records the results. This includes disposable probes
and fixture-only work. Fill free slots with independent checklist items
when their implementation can proceed without overlapping.

### Assign one worker per checklist item

Use one top-level checkbox in `MAP.md` as one worker assignment. Give
that worker the entire remaining implementation for the checkbox, with
one brief that inventories the gaps against current Rust and Blood
callers. Include declarations, scope and permission checks, dispatch,
result shape, and persistence where required. Organize the brief in
sections so the worker can land related changes incrementally under the
same assignment. If a worker already owns part of the checkbox, expand
their brief and continue in their thread.

Use parallel worker slots for distinct MAP checkboxes within the user's
priority order. The integration owner fixes missing or incorrect
implementation after handoff, then verifies the full checkbox.

1. **Define behavior first.** Identify the Rust reference and describe
   inputs, outputs, errors, state ownership, and the wave's acceptance
   test. Mark which decisions are shared between lanes. Keep Blood
   signatures provisional while you inspect the port candidates.
2. **Generate the starter as the integration owner.** Pick the smallest
   useful trusted Rust input and translate shared targets once. Try
   paint2blood first for standalone pure functions. Use the local
   Blood Anything [typed workflow](../blood-anything/references/automation.md)
   with `ba.py translate --rustc` for enum-heavy or crate-aware input, or
   when paint2blood leaves a stub. Check that the local typed driver uses
   Forge. For transport or storage wiring without a suitable candidate,
   record what you inspected and write a small implementation draft by hand.
3. **Review the generated bodies.** Inspect the source and its diagnostics
   together. Identify the exact code to keep, edits still needed, and TODOs
   that matter to the assignment. Record generation counts, compiler checks,
   and runtime comparisons separately.
4. **Finalize interfaces and prepare the starter in place.** Use the
   behavior contract to choose Blood types, ownership, services, and
   errors. When implementation is authorized, put relevant generated or
   adapted code in the module the worker will edit. Adapt namespaces
   and shared types, and mark remaining work where it belongs. The target
   `.blood` file must contain an implementation draft visible in Git
   changes before dispatch. A contract alone or a draft in scratch does
   not satisfy the handoff. Partial bodies and TODOs are fine. Run
   `blood check` where possible and record what passed or what needs the
   worker's first edit. Keep unfinished paths out of live dispatch.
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
   the brief and states that the assignment is implementation only.
   Remove any instructions in the brief that assign test or fixture
   edits, build commands, or verification to the worker. Follow the
   user's concurrency limit and the provider's
   retry delay. Before dispatch, check `git status --short` for the target
   files, including new untracked files, and confirm each brief names the
   actual starter function. Dispatch when authorized.

When several lanes add functions used by one entry point, keep the entry
point wiring out of the shared package until those functions bind.
For an early integration check, the integration owner can wire the
functions in a scratch package and keep the temporary bindings there.
If a focused test cannot load because another lane is editing the
shared package, send the diagnostic to that lane and continue with a
disposable probe if useful. Include the native sources required to
link the probe's tests. Rerun the focused check in the shared checkout
once the blocking file compiles.

## Draft and compare with paint2blood

Fetch a pinned revision of [paint2blood](https://github.com/haalp/paint2blood)
with `giget` into the wave's ignored scratch directory and read its bundled
skill. Use `scan`, `prime`, `draft` and `check` on a narrow trusted Rust
fixture. Record the source and tool revisions. Hold the tool's cache in
scratch. The pilot used its own Cargo adapter in a separate target directory
with the user's approval. Rust Host builds and tests use Forge.

For validators, include valid values, near misses and boundary cases in
`paint.json`. An all-rejecting default sample did not check the Bash ID
draft. Both generators matched Rust on 66 targeted and 160 held-out
inputs once the domain was supplied. For the permission-mode predicate,
paint2blood left a stub for a Rust alternation pattern. The typed
`ba.py --rustc` draft retained the enum and matched all nine mode pairs.
Use one comparison harness for a given slice. Keep SQLite, Git effects,
Iroh streams and restart verification in the Host tests.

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

## Close the checklist after handoff

A worker completion notification starts the integration owner's work.
Inspect the actual patch and compare each assigned Rust module with its
Blood counterpart and the relevant Rust test cases. Fix missing behavior,
incorrect ports, and integration failures yourself. Add or update focused
Blood cases when a Rust assertion has no equivalent coverage.

Run the focused checks on the integrated files and fix and rerun failures
you can resolve. Once all in-scope modules meet the checkbox criteria,
check it in `MAP.md` and update `PROGRESS.md` in the same pass. If a
concrete dependency blocks a case, record the exact missing behavior and
what would unblock it, then continue the independent work.

Run integrated headless E2E at the end, once the modules are connected,
using the [blood-rewrite-e2e skill](../blood-rewrite-e2e/SKILL.md).

## Record progress and reconcile the map

Update `PROGRESS.md` and `MAP.md` together after verification. The map
tracks current acceptance status. The progress log preserves the evidence
and changes across revisions. For each independently verifiable slice,
record:

- **Scope and revision.** Name the operation, role, permission mode, entry
  point, and Rust reference. Record the verified revision or identify the
  working-tree changes checked before the commit.
- **Implementation.** Link the production grant and dispatcher or route.
  Mention migration, prior state, retry, interruption, or restart behavior
  when the slice changes it.
- **Verification.** Record the command or named scenario, the result, and
  the concrete positive and refusal assertions. Distinguish compilation,
  focused tests, Rust/Blood comparison, and headless acceptance through the
  normal Host entry point. Record failures or skipped coverage that affect
  the remaining work.
- **Map result.** Check off the exact behavior proved. If a parent stays
  open, record the verified child and name the remaining roles or cases.
  For each remaining gap, link the reproducer or missing assertion and
  state the condition that closes it.

For example, a Full Access Worker `git.status` receipt over Iroh with a
foreign Project refusal closes those cases. A pinned `git.show` result or
Restricted Worker grant needs separate evidence. Record a regression rerun
against the existing item, and keep any new behavior in its own item.

## Refine after a wave

When closing a wave, review worker handoffs and user feedback. Use
observed evidence such as when the translation arrived, which reused
bodies passed the integration owner's tests, artifact paths that workers could open,
interface changes after dispatch, and rate-limit responses. If a lesson
changes how to prepare future waves, revise the relevant step in this
skill before handing back. Keep wave-specific results and open items in
the brief or progress log. Record guesses as hypotheses in the brief.
Keep the skill as-is when the guidance already fits, and check changed
commands and links when you revise it.
