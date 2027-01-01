# Orchestration Mode Reference (`seq`, `dag`, `max`)

Pass `{ revision, modes: { seq, dag?, max?, omitted_reasons?, coverage: { seq, dag?, max? } } }` to `specify.submit` (`coverage` is nested **inside `modes`**, never at the top level).

## Shared rules
- **`seq` is always required.** `dag` and `max` are **optional** — omit a mode **only** when it genuinely adds no value for the task, and provide a concise justification in `modes.omitted_reasons.<mode>` (`<= 512` chars). Do **not** include an `omitted_reasons` entry for a mode you submit.
- Every step needs a unique `id` (`1–64` chars, `[A-Za-z0-9_-]`) and a **concise, human-readable** `title` (`1–128` chars, including `contract_freeze`). The UI renders `title` directly on each graph card, so aim for `2–6` action-first words (e.g. `"Freeze watch cleanup"`, `"Implement auth handlers"`) — omit full file paths and deliverable IDs; put details in `summary` or Worker handoffs.
- `modes.coverage.{seq,dag?,max?}` keys are **non-verify** step IDs (`todo`, `work_slice`, `contract_freeze` — **never** `verify`). Include `coverage.dag` iff `modes.dag` is present, and `coverage.max` iff `modes.max` is present. Each value is a non-empty array of deliverable IDs matching that step's `project_id`, and each deliverable appears **exactly once** per included mode.
- Every deliverable's prerequisites (`requires`) must be covered by an **ancestor** step or the **same** step (never a sibling parallel step or downstream step).
- `<= 32` unique `depends_on` entries per step.

## When to include vs omit each mode
- **`seq` (always required):** `builder: { agent_id, model, options }`, `2–33` steps total — ordered `todo` steps followed by one final `verify` step (`id != "builder"`, `verify.depends_on` is `[]`, `["builder"]`, or `[<last_todo_id>]`).
  - Write `todo` steps so a **small Worker model with low thinking** can execute them cleanly in order: concrete, atomic, action-first, foundation/contract before consumers/tests, no vague mega-todos and no artificial micro-noise.
- **`dag` (optional):** include whenever the task has **`>= 2` independent work slices** (cross-project OR disjoint files inside the same Project).
  - Omit `dag` (with `omitted_reasons.dag`) **only** for trivial single-file edits, strictly coupled 2-file fixes, or strictly linear prerequisite chains where max parallel width is `1`.
  - Do **not** omit `dag` lazily just because slices share a Project if they touch disjoint files.
  - Shape: `1–64` `work_slice` steps, exactly `1` `verify` step (transitively follows every step), `0` `todo`/`contract_freeze` steps, acyclic.
- **`max` (optional):** include whenever a **shared contract freeze or greenfield scaffolding step unlocks `>= 2` parallel `work_slice` Workers** (either cross-project OR single-project fan-out).
  - Omit `max` (with `omitted_reasons.max`) when there are too few deliverables (e.g. `<= 2` independent or serial deliverables), no shared foundation/contract/scaffolding exists, or fewer than `2` Workers can run in parallel after `contract_freeze`. Never fabricate a `1` Leader → `1` Worker `max` plan just to fill the field.
  - Shape: `1–64` `work_slice` steps, `1` `verify` step (transitively follows every step), `0` `todo` steps, and `1..=projects.len()` `contract_freeze` steps (at most one per Project). Every `contract_freeze` has a concise `title`, `depends_on: []`, and a non-empty `summary` (`<= 1024` chars).
  - **What `contract_freeze` covers:** not just writing interface/type files. For **new** features or modules whose directories/files **do not yet exist**, include **scaffolding** (creating directories, stub/interface files, exports, shared wiring/config skeletons) so Workers can build in parallel without conflicts. For **existing** files/directories you observed in the repo, freeze/lock the existing contract/surface — **do not write "create"** for paths that already exist. Describe what the Build freeze step produces/locks (do not mix in Specify-phase "no source edits" rules).
  - **Deliverable budget (no duplicates):** every non-verify step owns at least one unique deliverable ID, so `(contract_freeze count + work_slice count) <= deliverables.len()`. Never assign the same deliverable to both a `contract_freeze` and a `work_slice`.
  - **Prerequisites:** because `contract_freeze` always has `depends_on: []` (no ancestor steps), **only assign deliverables with no cross-step `requires` to a `contract_freeze`**; assign any deliverable that depends on another step's deliverable to a `work_slice`. **Every `work_slice` must transitively depend on ALL `contract_freeze` steps.**

## Examples (illustrative IDs only — always use the saved revision's actual Project and deliverable IDs)

### `seq` only (trivial or strictly serial)
```json
{
  "revision": 1,
  "modes": {
    "seq": {
      "builder": { "agent_id": "worker", "model": null, "options": {} },
      "steps": [
        { "kind": "todo", "id": "t_helper", "title": "Update warning formatter" },
        { "kind": "todo", "id": "t_tests", "title": "Add formatter unit tests" },
        { "kind": "verify", "id": "v_seq", "title": "Verify warning tests", "agent": { "agent_id": "worker", "model": null, "options": {} }, "depends_on": ["t_tests"] }
      ]
    },
    "omitted_reasons": {
      "dag": "Single-file change cannot run in parallel.",
      "max": "No shared contract or parallel fan-out after freeze."
    },
    "coverage": {
      "seq": { "t_helper": ["d_warn"], "t_tests": ["d_warn_tests"] }
    }
  }
}
```

### All three modes (`seq`, `dag`, `max` — parallel fan-out after freeze)
```json
{
  "revision": 1,
  "modes": {
    "seq": {
      "builder": { "agent_id": "worker", "model": null, "options": {} },
      "steps": [
        { "kind": "todo", "id": "t_auth_c", "title": "Define auth contract" },
        { "kind": "todo", "id": "t_auth", "title": "Implement auth" },
        { "kind": "todo", "id": "t_bill_c", "title": "Define billing contract" },
        { "kind": "todo", "id": "t_bill", "title": "Implement billing" },
        { "kind": "verify", "id": "v_seq", "title": "Verify all", "agent": { "agent_id": "worker", "model": null, "options": {} }, "depends_on": ["t_bill"] }
      ]
    },
    "dag": {
      "steps": [
        { "kind": "work_slice", "id": "w_auth_c", "title": "Define auth contract", "project_id": "proj_x", "depends_on": [], "agent": { "agent_id": "worker", "model": null, "options": {} } },
        { "kind": "work_slice", "id": "w_auth", "title": "Implement auth", "project_id": "proj_x", "depends_on": ["w_auth_c"], "agent": { "agent_id": "worker", "model": null, "options": {} } },
        { "kind": "work_slice", "id": "w_bill_c", "title": "Define billing contract", "project_id": "proj_y", "depends_on": [], "agent": { "agent_id": "worker", "model": null, "options": {} } },
        { "kind": "work_slice", "id": "w_bill", "title": "Implement billing", "project_id": "proj_y", "depends_on": ["w_bill_c"], "agent": { "agent_id": "worker", "model": null, "options": {} } },
        { "kind": "verify", "id": "v_dag", "title": "Verify all", "agent": { "agent_id": "worker", "model": null, "options": {} }, "depends_on": ["w_auth", "w_bill"] }
      ]
    },
    "max": {
      "steps": [
        { "kind": "contract_freeze", "id": "f_auth", "title": "Freeze auth contract", "project_id": "proj_x", "depends_on": [], "summary": "Lock auth endpoints, schemas, and errors.", "agent": { "agent_id": "worker", "model": null, "options": {} } },
        { "kind": "contract_freeze", "id": "f_bill", "title": "Freeze billing contract", "project_id": "proj_y", "depends_on": [], "summary": "Lock billing events, payloads, and bindings.", "agent": { "agent_id": "worker", "model": null, "options": {} } },
        { "kind": "work_slice", "id": "m_auth", "title": "Implement auth", "project_id": "proj_x", "depends_on": ["f_auth", "f_bill"], "agent": { "agent_id": "worker", "model": null, "options": {} } },
        { "kind": "work_slice", "id": "m_bill", "title": "Implement billing", "project_id": "proj_y", "depends_on": ["f_auth", "f_bill"], "agent": { "agent_id": "worker", "model": null, "options": {} } },
        { "kind": "verify", "id": "v_max", "title": "Verify all", "agent": { "agent_id": "worker", "model": null, "options": {} }, "depends_on": ["m_auth", "m_bill"] }
      ]
    },
    "coverage": {
      "seq": { "t_auth_c": ["d_auth_spec"], "t_auth": ["d_auth"], "t_bill_c": ["d_bill_spec"], "t_bill": ["d_bill"] },
      "dag": { "w_auth_c": ["d_auth_spec"], "w_auth": ["d_auth"], "w_bill_c": ["d_bill_spec"], "w_bill": ["d_bill"] },
      "max": { "f_auth": ["d_auth_spec"], "f_bill": ["d_bill_spec"], "m_auth": ["d_auth"], "m_bill": ["d_bill"] }
    }
  }
}
```

## Common rejection checks

| Error | Fix |
| --- | --- |
| `invalid_or_duplicate_step` | Unique `id` (`1–64` `[A-Za-z0-9_-]`) and concise non-empty `title` (`<= 128` chars) on every step, including `contract_freeze`. |
| `omitted_reason_required` / `invalid_omitted_reason` | Provide a concise `omitted_reasons.<mode>` (`<= 512` chars) for each omitted optional mode (`dag`/`max`), and never for an included mode. |
| `invalid_sequential_steps` | `seq`: `2–33` steps, `todo`s first, final `verify`, no `id: "builder"`. |
| `invalid_sequential_verify` | Set `seq` `verify.depends_on` to `[]`, `["builder"]`, or `[<last_todo_id>]`. |
| `invalid_parallel_steps` / `invalid_parallel_step_kind` | `dag`/`max`: `>= 1` `work_slice`, `1` `verify`, no `todo`; `max` needs `>= 1` `contract_freeze`, `dag` forbids it. |
| `invalid_contract_freeze` / `duplicate_contract_freeze_project` | At most one `contract_freeze` per Project; `depends_on: []`; non-empty `summary` (`<= 1024` chars). |
| `worker_must_follow_contract_freeze` | Every `work_slice` in `max` must transitively depend on **all** `contract_freeze` steps. |
| `coverage_required` / `coverage_unknown_step` | Nest `coverage` inside `modes`; include `coverage.<mode>` iff `modes.<mode>` is present; keys are non-verify step IDs only. |
| `deliverable_unassigned` / `deliverable_duplicate_assignment` | Every non-verify step gets `>= 1` deliverable; each deliverable appears exactly once per included mode. |
| `deliverable_wrong_project` | Match each deliverable's `project_id` to its assigned step's `project_id`. |
| `deliverable_prerequisite_unsatisfied` | Put prerequisites in an ancestor step or the same step (never a sibling or downstream step). |
| `cycle_or_unknown_dependency` | Break mutual `depends_on` edges; introduce a `contract_freeze` for shared interfaces. |
| `overlapping_owned_paths` | Narrow parallel same-Project slice prefixes so no two overlap. |
