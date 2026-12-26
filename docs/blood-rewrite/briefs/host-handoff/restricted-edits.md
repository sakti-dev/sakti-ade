# Restricted structured edits

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/workers/{permission_dispatch,permission_continuation}.blood` | Existing canonical action identity, mode checks and one-shot consent. |
| `apps/host-blood/src/toolkits/workspace/structured.blood` | Existing edit and bounded patch parser. |
| `apps/host/src/toolkits/workspace/apply_patch.rs` | Rust preflight resolves every source and destination before effects. |

Own Worker permission modules, workspace structured tools, and
`transport/restricted_runtime.blood`. Parent owns public E2E.
Use strict validated DTOs, exact canonical actions and the active
Mission/Project/attempt/generation fence for edit and patch. Ask mode
requires one-shot approval before any mutation. Reuse the existing
read/write and confinement layers. Extend Delete and Move only through
an authority-checked filesystem boundary. Preflight all patch paths
and expected inputs before effect. Handle partial application explicitly
so a retry cannot repeat already-applied effects or overwrite unrelated
data. Preserve existing full-access tool behavior and avoid new shell
authority. First tests use a denied structured edit, stale consent,
approval with changed arguments, and a multi-target confined patch.
