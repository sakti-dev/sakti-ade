# Workspace anchored reads and hashline edits

The source audit found Rust returns a tag and anchored text for editable
Worktree reads. A later `hashline_edit` relies on the corresponding session
snapshot. Port the shared behavior before binding the tool in live dispatch.
The parent owns Worker permission admission, session lifetime, file persistence,
combined differential tests, and fake ACP over Iroh.

Rust source is the workspace tree at `59798d0c`. The translation input is
`.scratch/blood-rewrite/workspace-hashline/format.rs`, which extracts four
unchanged helpers from `crates/hashline-edit/src/modes/hashline/format.rs`.
The only adjustment makes the validator public for the differential adapter.
The cached paint2blood pilot generated all four bodies. After widening the tag
domain, `check` compared 202 validator inputs and 300 inputs for each formatter,
with zero differences. The in-place Blood starters use the generated formatting
and a direct version of the generated ASCII byte test. Rust parsing, normalized
file hashing, snapshot storage, and application still need implementation.
The raw output and fixture are under `.scratch/blood-rewrite/workspace-hashline/paint/`.
No typed translation was needed for these four successfully drafted helpers.

- [Anchored reads and snapshots](anchored-read.md)
- [Single-file edit engine](edit-engine.md)
- [Skill selection and reads](skill-read.md)
- [Managed script request](script-tool.md)
