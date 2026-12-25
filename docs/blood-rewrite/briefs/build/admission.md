# Build admission

Read the [wave and shared guidance](README.md). Own
`apps/host-blood/src/missions/build/` except `contract.blood` and its
colocated tests.

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/missions/build/contract.blood` | Implement `Builds` using a fake `Bases` for the first test. |
| `apps/host/src/missions/build/approval.rs:232` | Follow request identity, replay before effects, and approved-revision gate near line 368. |
| `apps/host/reylo/schema.sql:196` | Use the existing delivery gate and Build tables as the schema reference. |
| `.scratch/blood-rewrite/build/protocol/translation.json` and `port.blood:1540` | Coverage validation is blocked on collection types. Use the saved Specify revision and deliverable rather than porting orchestration coverage here. |

1. On a migrated disposable DB, authorize an approved revision twice
   and assert one Build ID and one operation. Changed payload with the
   same request ID is a conflict. An unapproved or stale revision has
   no side effects.
2. Store the exact selected deliverable and base with the authorization.
   Check the single-Project scope, approved revision, and uniqueness
   inside the write transaction. Get the base from `Bases`, then recheck
   the gate before committing. Read the saved authorization on replay.
3. Confirm reopening returns the original base even after the live base
   changes. Keep the saved authorization readable after a retry.
   Hand off the concrete layer and any schema patch needed. The owner
   lands shared migration metadata.

The first slice deliberately narrows Build admission to one approved
deliverable. Keep the contract's error cases and report any differences
from Rust. Use Forge with the shared verification limits.
