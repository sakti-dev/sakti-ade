---
name: dot-handoff
description: Collaboratively plan repository changes, package approved implementation specs (.dot/project.zip + .dot/DOT_PROMPT.md) for an external implementor (Dot), and apply/verify returned patches (.dot/changes.patch + .dot/HANDOFF.md). Use whenever the user wants to plan work for Dot, hand off implementation/fixes to Dot, or integrate a patch returned by Dot.
---

# Dot Handoff Workflow (Local Planner + External Worker)

You are the **Local Planner & Integrator**. You have direct access to the live repository, terminal, and user conversation. **Dot** is an external high-context **Worker/Implementor** that receives a `.zip` snapshot plus an implementation spec, writes the code changes without running local builds, and returns `.dot/changes.patch` + `.dot/HANDOFF.md`.

Never commit `.dot/`.

---

## Phase 1: Interactive Planning (Default Entry)

When the user discusses a feature, refactor, or bug fix intended for Dot:

1. **DO NOT edit project source files** during planning unless the user explicitly decides to implement locally instead of handing off to Dot.
2. **Ground yourself in the repo first:** Read the relevant source files, types, schemas, configs (`package.json`, `Cargo.toml`, etc.), and call sites before proposing anything.
3. **For bugs/fixes:** Run targeted local checks (typecheck, linter, or failing tests) to capture the exact failing output and root cause.
4. **Collaborate on a concrete plan:** Present a clear, file-level implementation plan covering:
   - Exact files to create, modify, or delete
   - Key interfaces, data shapes, and invariants
   - Edge cases and explicit out-of-scope boundaries
   - Local verification commands
5. Iterate conversationally with the user until the plan is solid and the user signals readiness to hand off (e.g., "pack", "bungkus", "kirim ke dot", "gas").

---

## Phase 2: Package for Dot (When Plan Is Approved)

Once the user approves the plan for handoff:

1. **Generate the clean snapshot** by running the bundled `scripts/dot-zip.sh` inside this skill's directory (which outputs `.dot/project.zip` at the repo root and excludes `.dot/` and `.env*`).
2. **Write `.dot/DOT_PROMPT.md`** containing the finalized, unambiguous implementation spec using this exact structure:

```markdown
# Dot Implementation Spec

- **Mode:** IMPLEMENT | FIX
- **Objective:** <1-3 clear sentences defining the exact outcome>

## Approved Implementation Plan

1. `path/to/file.ts` — <exact changes, functions/types to add or update, behavior rules>
2. ...

## Contracts & Invariants (MUST FOLLOW)

- <types, API shapes, edge cases, or constraints Dot must strictly preserve>

## Current Context & Constraints

- **Stack / Versions:** <brief summary from repo configs>
- **Local Logs / Errors (if FIX):** <concise relevant stack trace or check output>
- **Out of Scope (DO NOT TOUCH):** <files or modules Dot must leave untouched>

## Acceptance Criteria

1. <concrete, locally verifiable condition>
2. ...

## Local Verification Commands

- `<exact typecheck / lint / test commands that will run after patch apply>`
```

````

3. **Report concisely:** Confirm `.dot/project.zip` size/file count and `.dot/DOT_PROMPT.md` readiness, and prompt the user to upload both files to Dot.

---

## Phase 3: Apply & Verify (When Dot Returns a Patch)

When the user says Dot's output is ready (e.g., "apply patch", "sudah di .dot", "cek hasil dot"):

1. **Read `.dot/HANDOFF.md` first**, paying close attention to `Invariants (DO NOT BREAK)` and `Static Watchouts`.
2. **Inspect and apply `.dot/changes.patch`:**
   - Preview with `git apply --stat .dot/changes.patch`.
   - Apply with `git apply --3way .dot/changes.patch`.
   - If hunks fail: run `git apply --reject .dot/changes.patch`, inspect every `*.rej` file, integrate each hunk manually while preserving the approved plan and `HANDOFF.md` invariants, then delete all `*.rej` files.
3. **Verify & fix minor issues (max 3 iterations):**
   - Run the local verification commands (typecheck, lint, build, tests).
   - Fix minor mechanical issues directly (imports, small type mismatches, lint rules, minor test adjustments).
   - **HARD RULE:** Never bypass invariants, delete new logic, add arbitrary `any`/`@ts-ignore`, or skip tests just to force a green check.
4. **Auto-escalate if blocked:** If errors persist after 3 iterations or expose a deeper flaw:
   - Stop forcing fixes.
   - Re-run `scripts/dot-zip.sh` to refresh `.dot/project.zip`.
   - Write a new `.dot/DOT_PROMPT.md` with `Mode: FIX` containing what was applied, `git diff --stat`, exact error logs, and where the implementation failed.
   - Tell the user the updated `.dot/project.zip` + `.dot/DOT_PROMPT.md` are ready to send back to Dot.
5. **Report on success:** Summarize `git status -s`, any minor local fixes made outside Dot's patch, and verification results. Do **not** run `git commit` unless requested.

```

```
````
