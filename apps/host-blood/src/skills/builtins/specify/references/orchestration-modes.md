# Orchestration Mode Reference (`seq`, `dag`, `max`)

Pass `{ revision, modes: { seq, dag, max, coverage: { seq, dag, max } } }` to `specify.submit` (`coverage` is nested **inside `modes`**, never at the top level).

## Shared rules
- Every step needs a unique `id` (`1–64` chars, `[A-Za-z0-9_-]`) and non-empty `title` (`1–128` chars, including `contract_freeze`).
- `modes.coverage.{seq,dag,max}` keys are **non-verify** step IDs (`todo`, `work_slice`, `contract_freeze` — **never** `verify`). Each value is a non-empty array of deliverable IDs matching that step's `project_id`, and each deliverable appears **exactly once** per mode.
- Every deliverable's prerequisites (`requires`) must be covered by an **ancestor** step or the **same** step (never a sibling parallel step or downstream step).
- `<= 32` unique `depends_on` entries per step.

## Modes
- **`seq`:** `builder: { agent_id, model, options }`, `2–33` steps total — ordered `todo` steps followed by one final `verify` step (`id != "builder"`, `verify.depends_on` is `[]`, `["builder"]`, or `[<last_todo_id>]`). Do not invent fake parallel splits for trivial single-file changes.
- **`dag`:** `1–64` `work_slice` steps, exactly `1` `verify` step (transitively follows every step), `0` `todo`/`contract_freeze` steps, acyclic. Keep parallel same-Project slices on disjoint `owned_paths`.
- **`max`:** `1–64` `work_slice` steps, `1` `verify` step (transitively follows every step), `0` `todo` steps, and `1..=projects.len()` `contract_freeze` steps (at most one per Project). Every `contract_freeze` has `title`, `depends_on: []`, non-empty `summary` (`<= 1024` chars), and owns its own deliverable ID separate from `work_slice`s (so a Project with both a freeze and a `work_slice` needs `>= 2` deliverables). **Every `work_slice` must transitively depend on ALL `contract_freeze` steps.**

## Minimal example (illustrative IDs only — always use the saved revision's actual Project and deliverable IDs)

```json
{
  "revision": 1,
  "modes": {
    "seq": {
      "builder": { "agent_id": "worker", "model": null, "options": {} },
      "steps": [
        { "kind": "todo", "id": "t_auth_c", "title": "Define auth spec" },
        { "kind": "todo", "id": "t_auth", "title": "Implement auth" },
        { "kind": "todo", "id": "t_bill_c", "title": "Define billing spec" },
        { "kind": "todo", "id": "t_bill", "title": "Implement billing" },
        { "kind": "verify", "id": "v_seq", "title": "Verify all", "agent": { "agent_id": "worker", "model": null, "options": {} }, "depends_on": ["t_bill"] }
      ]
    },
    "dag": {
      "steps": [
        { "kind": "work_slice", "id": "w_auth_c", "title": "Define auth spec", "project_id": "proj_x", "depends_on": [], "agent": { "agent_id": "worker", "model": null, "options": {} } },
        { "kind": "work_slice", "id": "w_auth", "title": "Implement auth", "project_id": "proj_x", "depends_on": ["w_auth_c"], "agent": { "agent_id": "worker", "model": null, "options": {} } },
        { "kind": "work_slice", "id": "w_bill_c", "title": "Define billing spec", "project_id": "proj_y", "depends_on": [], "agent": { "agent_id": "worker", "model": null, "options": {} } },
        { "kind": "work_slice", "id": "w_bill", "title": "Implement billing", "project_id": "proj_y", "depends_on": ["w_bill_c"], "agent": { "agent_id": "worker", "model": null, "options": {} } },
        { "kind": "verify", "id": "v_dag", "title": "Verify all", "agent": { "agent_id": "worker", "model": null, "options": {} }, "depends_on": ["w_auth", "w_bill"] }
      ]
    },
    "max": {
      "steps": [
        { "kind": "contract_freeze", "id": "f_auth", "title": "Freeze auth spec", "project_id": "proj_x", "depends_on": [], "summary": "Lock auth endpoints, schemas, and errors.", "agent": { "agent_id": "worker", "model": null, "options": {} } },
        { "kind": "contract_freeze", "id": "f_bill", "title": "Freeze billing spec", "project_id": "proj_y", "depends_on": [], "summary": "Lock billing events, payloads, and bindings.", "agent": { "agent_id": "worker", "model": null, "options": {} } },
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
| `invalid_or_duplicate_step` | Unique `id` (`1–64` `[A-Za-z0-9_-]`) and non-empty `title` (`<= 128` chars) on every step, including `contract_freeze`. |
| `invalid_sequential_steps` | `seq`: `2–33` steps, `todo`s first, final `verify`, no `id: "builder"`. |
| `invalid_sequential_verify` | Set `seq` `verify.depends_on` to `[]`, `["builder"]`, or `[<last_todo_id>]`. |
| `invalid_parallel_steps` / `invalid_parallel_step_kind` | `dag`/`max`: `>= 1` `work_slice`, `1` `verify`, no `todo`; `max` needs `>= 1` `contract_freeze`, `dag` forbids it. |
| `invalid_contract_freeze` / `duplicate_contract_freeze_project` | At most one `contract_freeze` per Project; `depends_on: []`; non-empty `summary` (`<= 1024` chars). |
| `worker_must_follow_contract_freeze` | Every `work_slice` in `max` must transitively depend on **all** `contract_freeze` steps. |
| `coverage_required` / `coverage_unknown_step` | Nest `coverage` inside `modes`; keys are non-verify step IDs only (never `verify`). |
| `deliverable_unassigned` / `deliverable_duplicate_assignment` | Every non-verify step gets `>= 1` deliverable; each deliverable appears exactly once per mode. |
| `deliverable_wrong_project` | Match each deliverable's `project_id` to its assigned step's `project_id`. |
| `deliverable_prerequisite_unsatisfied` | Put prerequisites in an ancestor step or the same step (never a sibling or downstream step). |
| `cycle_or_unknown_dependency` | Break mutual `depends_on` edges; introduce a `contract_freeze` for shared interfaces. |
| `overlapping_owned_paths` | Narrow parallel same-Project slice prefixes so no two overlap. |
