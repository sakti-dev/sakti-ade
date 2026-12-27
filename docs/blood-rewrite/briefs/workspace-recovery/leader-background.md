# Leader subagent background authority

Follow [the Blood worker guide](../README.md) and `AGENTS.md`. Own
`apps/host-blood/src/transport/leader_background.blood` and adjacent tests.
The parent owns the Specify runner, Iroh coordinator and end-to-end test.

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/transport/leader_background.blood` | Keep `leader_child_parent_material` and its SQL row shape. Build a role-specific grant and tick around it. |
| `apps/host/src/toolkits/subagents/continuity.rs` | Match `PARENT_STAMP_SPECIFY`, `assignment_parent_stamp_sqlx`, `Live.live` and pinned mounts. |
| `apps/host-blood/src/transport/plan_background.blood` | Reuse the claim/restore/run sequence and preserve a lost claim without settling another executor's attempt. |
| `apps/host-blood/src/missions/specify/run.blood` | Parent will bind the grant at the Specify/Leader turn seam after your API compiles. |

Use exactly the host-selected Project pins, parent selection and phase.
Allow a normally completed Leader turn to retain an already admitted
background child while the persisted stamp matches. Deny changed
selection, permission, phase or pins, and failed or cancelled parents.
Do not admit from a completed turn. Success should run through the normal
background journal, with cancellation fencing old attempts. Expose a
typed parent grant builder and tick so the parent can wire both sides.
Keep production route wiring outside your lane.

The starter ports the Rust SQL verbatim because this lane is lifecycle
and Git orchestration. No typed translator run applies to that SQL.
Report starter reuse, focused checks and unfinished cases.
