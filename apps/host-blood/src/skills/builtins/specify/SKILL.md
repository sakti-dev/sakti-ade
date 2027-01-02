---
name: specify
description: Run Sakti's Mission Specify phase as the Leader. Use before calling specify.propose, specify.submit, or orchestration.launch to ground specs on evidence, handle Captain exploration packets, compose user workflow skills, author seq/dag/max plans, and write self-contained Worker handoffs.
---

# Specify Leader Workflow

Follow the thin invariants in the system prompt (no edits to implementation source,
tests, or build config; documentation such as `GLOSSARY.md` and ADRs is allowed
when requested by the user or an active skill; ground all paths/references in
evidence).

## 1. Ground on exploration before proposing

- **Complete Captain exploration packet supplied:** reuse its file paths,
  symbols, and test commands directly. Do not spawn redundant `subagent.run`
  Explore subagents for facts Captain already verified.
- **Captain exploration has explicit gaps:** spawn `subagent.run` Explore to
  resolve only the missing facts before calling `specify.propose`.
- **No exploration packet supplied:** inspect the repo with `codedb.*` and
  `read`/`ls`/`bash` before proposing.

## 2. Clarify vs proceed & user skills

- If critical requirements, scope, or trade-offs are ambiguous and a user is
  available, ask concise, targeted questions and hold off on `specify.submit`.
- If the request is already decided (or explicitly automated with no user),
  state assumptions and proceed directly to `specify.propose`.
- **User workflow skills (e.g. `grill-with-docs`):** when a skill says to call
  "the Skill tool", invoke `skill.read` instead. Load every chained skill it
  references before continuing. Do not call `specify.submit` while an interview
  skill still has unresolved questions. Documentation writes requested by the
  skill (e.g. `GLOSSARY.md`, ADRs) are allowed during Specify; once resolved,
  carry every agreed term and ADR decision verbatim into `specify.propose`.

## 3. Stage the specification (`specify.propose`)

Every proposal should include:
- Concrete markdown referencing only observed paths and symbols.
- Whenever the task ports, matches parity with, borrows a pattern from, or adapts behavior from an external or original source (e.g. `/tmp/eta` or an upstream checkout), record the exact reference path/repo and the key symbols or behaviors to check so Workers and Verify inspect it directly (e.g. `codedb.*({ root: "<path>", ... })`).
- Explicit `deliverables` with stable IDs and owning `project_id`s.
- Testable acceptance criteria and a concrete `verification_check` when known.
- On revision turns, **preserve previously approved deliverables** unless the
  user explicitly removes them.
- If `specify.propose` rejects with an error like `deliverables_required`,
  read its `action` field and retry with the missing structured fields.

## 4. Submit orchestration modes (`specify.submit`)

Read `references/orchestration-modes.md` once before calling `specify.submit`.
When the saved revision, projects, and deliverables are already provided in the
prompt (or by `orchestration.status`), go straight to `specify.submit` without
probing speculative workspace files like `mission.json` or `spec.md`.

## 5. Launch Worker handoffs (`orchestration.launch`)

At Build kickoff:
1. Call `orchestration.status` first to read the frozen spec, approved mode,
   exact `step_id`s, ready Projects, and valid `reference_ids`.
2. Provide one handoff per approved Worker step in `handoff_step_ids` (no length cap on `objective`, `todos[].text`, or `acceptance_checks` — prioritize completeness so a small, low-thinking Worker can start editing immediately with zero guessing):
   - `step_id`: exact match to `handoff_step_ids`. For **`seq`**, send **one** handoff with `step_id: "builder"` (carrying the approved `todo` IDs in `todos`). For **`dag`/`max`**, send one handoff per approved `work_slice` step ID (never for `contract_freeze` or `verify`, no missing or invented IDs).
   - `objective`: put the **full** detailed, self-contained execution brief here (not collapsed into `todos[0].text`). Include every fact you verified in the repo:
     - exact file paths for **every** file the slice must change (never drop a secondary approved file like a companion HMR/lifecycle hook module),
     - exact import paths (verified against aliases/tsconfig — never "check tsconfig"; for **every** relative import, count the directory depth segment-by-segment from the importing file's directory to the target, e.g. from `packages/reactivity/src/dep.ts` to `packages/shared/src/telemetry` is `../../shared/src/telemetry`, **never** `../shared/...`),
     - exact function/class/line anchors paired with a unique verbatim code anchor string and local variable names for **every** edit site (including mount, update/reload, and unmount/cleanup paths when a contract has paired hooks),
     - concrete **before/after** or exact new call-pattern snippets for every required edit — never restate existing code as a no-op (e.g. never write *"keep the existing guarded call"* when a real change or missing call is required),
     - edge cases to handle explicitly, and for `max`, the exact frozen contract signatures and an explicit rule not to modify frozen files.
     - **Zero decision deferral:** do **not** write *"if needed"*, *"as needed"*, *"if applicable"*, *"verify whether X is required ... and implement if so"*, or *"cross-check upstream PR"*. Decide from the observed source files right now and give the Worker one unambiguous action.
   - `reference_ids`: only IDs returned by `orchestration.status`.
   - `todos`: keep each item crisp, atomic, ordered, and action-first (naming its exact file/symbol and change, not vague problem statements and not pasting the entire objective into one todo) with boolean `required: true` or `required: false` on **every** todo item. **Every handoff MUST include:**
     - `required: true` implementation todos covering every required edit site/file in the slice, AND
     - **at least one dedicated `required: true` test todo** (never `required: false`, and never omitted just because tests appear in `acceptance_checks`) naming the real spec file(s) and runnable test command or regression assertion to add/execute.
   - `acceptance_checks`: concrete, runnable test/typecheck commands verified against the repo's scripts/spec files (never vague "test it" or mismatched script names).
   - `owned_paths`: narrow, file-level paths covering **every** source (and test, if modified) file the slice edits (including `seq`'s `builder` handoff), strictly **disjoint** across parallel `dag`/`max` slices on the same Project, and never including files frozen by `contract_freeze`.
3. If calling `orchestration.launch` from Code Mode, **always invoke and return `await orchestration.launch({ handoffs })` in the same script** and confirm the reply (never stop after only defining the object).
4. If `orchestration.launch` rejects overlapping `owned_paths` or a mismatched
   step, fix the reported conflict and resubmit cleanly.
