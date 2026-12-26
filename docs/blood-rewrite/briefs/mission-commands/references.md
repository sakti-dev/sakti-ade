# Specification revisions and references

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/transport/specification_references_wire.blood` | Implement revision-by-number, reference preview, and referenced-revision PUT. |
| `apps/host-blood/src/missions/specify/{sqlite,validation,lifecycle}.blood` | Reuse Spec storage and strict approval fencing. Own a new references module. |
| `apps/host/src/missions/specify/{http,references}.rs` | Use bounded reference capture, Worktree containment, immutable commit reads, budgets and exact replay. |
| `.scratch/blood-rewrite/mission-commands/reference_rules.rs` | Rust crate root extracted from the original OID and nonzero commit predicates. See typed results in the wave notes. |

Start with GET `/v1/missions/{id}/specification/revisions/1` on an
approved disposable revision, then port preview and referenced save.
Use an actual Git fixture and assert that later edits do not change
captured evidence. Cover invalid revision, cross-Project reference and
replay after restart. Preserve existing verification-check snapshot
and Mission ownership rules. Keep route and storage changes separate
from Build admission.

The Forge-backed typed translation emitted both predicates without
blocked bodies or diagnostics. The generated package passed
`blood check`. Use `valid_reference_commit` from
`apps/host-blood/src/missions/specify/reference_keys.blood` in place.
The adapted loop combines the two scans and retains the length,
lowercase ASCII and nonzero checks. See `port.blood` and
`translation.json` in `.scratch/blood-rewrite/mission-commands/typed/`.
