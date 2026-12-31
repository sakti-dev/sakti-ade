# Orchestration Mode Reference (`seq`, `dag`, `max`)

Read this reference before calling `specify.submit` with `OrchestrationModes`.

## Modes

### `seq` (Sequential)
- Use for single-file edits, tightly coupled changes, or when parallelism adds overhead without benefit.
- Contains ordered `todo` steps followed by a final `verify` step depending on prior steps.
- Do **not** invent fake parallel slices for a trivial one-file change.

### `dag` (Parallel DAG)
- Use when deliverables span independent Projects or disjoint file scopes.
- Every `work_slice` has an explicit `project_id`, `depends_on` list, and valid `agent`.
- Graph must be **acyclic**, cover every deliverable in `coverage.dag`, and include a final `verify` step depending on all leaf slices.
- Keep parallel same-Project slices on **disjoint** `owned_paths`.

### `max` (Contract-Freeze + Max Parallelism)
- Use when multiple Projects or slices share an interface/contract that should be locked before parallel implementation begins.
- Emit **exactly one** `contract_freeze` per Project that defines a shared contract, before dependent `work_slice`s (`depends_on` includes the freeze ID).
- Never emit duplicate `contract_freeze` steps for the same Project.
- Fill `coverage.max` for every deliverable and keep parallel `work_slice` scopes disjoint.

## Common rejection checks

- `coverage_required` / uncovered deliverable → map every deliverable ID in `coverage.{seq,dag,max}` to a step ID that delivers it.
- Cycle detected → break mutual `depends_on` edges; introduce a `contract_freeze` if two slices co-depend on one interface.
- `overlapping_owned_paths` → narrow or split file ownership so no two parallel slices own the same path prefix.
