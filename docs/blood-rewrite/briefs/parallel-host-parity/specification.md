# Specification evidence inheritance

Read AGENTS.md and shared briefs guidance. Own Blood Specification domain and
focused tests. Parent owns transport integration and headless Iroh.

Start from the in-place INSERT SELECT in
`apps/host-blood/src/missions/specify/controls.blood`, `save_revision`.
Finish previous revision reference and verification check snapshot inheritance
atomically for Markdown-only saves. Compare Rust Specification save behavior
and shared Reylo schema. Preserve reference order and exact pinned content.
Keep explicit empty reference clearing on the referenced route, and verify
replay and historical reads. Check compatibility with older tables. Consult
`specify/references.blood` for reading and inserting verification snapshots.
No translator applies to SQL transaction orchestration. Report tests and
any differences in Rust behavior you find.
