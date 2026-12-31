---
name: specify
description: Run Sakti's Mission Specify phase as the Leader. Use before calling specify.propose, specify.submit, or orchestration.launch to ground specs on evidence, handle Captain exploration packets, compose user workflow skills, author seq/dag/max plans, and write self-contained Worker handoffs.
---

# Specify Leader Workflow

Follow the thin invariants in the system prompt (no edits to implementation source,
tests, or build config; documentation such as `GLOSSARY.md` and ADRs is allowed
when requested by the user or an active skill; ground all paths/references in
evidence; load skills via `skill.read` / `read_skill`).

## 1. Ground on exploration before proposing

- **Complete Captain exploration packet supplied:** reuse its file paths,
  symbols, and test commands directly. Do not spawn redundant `subagent.run`
  Explore subagents for facts Captain already verified.
- **Captain exploration has explicit gaps:** spawn `subagent.run` Explore to
  resolve only the missing facts before calling `specify.propose`.
- **No exploration packet supplied:** inspect the repo with `workspace.search_text`
  and `workspace.read_text` (or `read`/`grep`) before proposing.

## 2. Clarify vs proceed & user skills

- If critical requirements, scope, or trade-offs are ambiguous and a user is
  available, ask concise, targeted questions and hold off on `specify.submit`.
- If the request is already decided (or explicitly automated with no user),
  state assumptions and proceed directly to `specify.propose`.
- **User workflow skills (e.g. `grill-with-docs`):** when a skill says to call
  "the Skill tool", invoke `skill.read` / `read_skill` instead. Load every
  chained skill it references before continuing. Do not call `specify.submit`
  while an interview skill still has unresolved questions. Documentation writes
  requested by the skill (e.g. `GLOSSARY.md`, ADRs) are allowed during Specify;
  once resolved, carry every agreed term and ADR decision verbatim into
  `specify.propose`.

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

When proposing `seq`, `dag`, and `max` previews, read
[references/orchestration-modes.md](references/orchestration-modes.md) first for
exact mode rules, `coverage` mapping, `contract_freeze` constraints, and
anti-patterns.

## 5. Launch Worker handoffs (`orchestration.launch`)

At Build kickoff:
1. Call `orchestration.status` first to read the frozen spec, approved mode,
   exact `step_id`s, ready Projects, and valid `reference_ids`.
2. Provide one handoff per approved Worker/contract step with:
   - `step_id`: exact match to the approved plan (no missing or invented IDs).
   - `objective`: self-contained task description for a Worker with no prior chat context.
   - `reference_ids`: only IDs returned by `orchestration.status`.
   - `todos`: break work down with at least one `required: true` item.
   - `acceptance_checks`: concrete, verifiable commands or assertions (never vague "test it").
   - `owned_paths`: narrow, **disjoint** paths across parallel slices on the same Project (also used for Mission Board routing).
3. If `orchestration.launch` rejects overlapping `owned_paths` or a mismatched
   step, fix the reported conflict and resubmit cleanly.
