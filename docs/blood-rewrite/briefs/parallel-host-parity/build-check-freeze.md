# Freeze and run a Blood-native Specify verification check

Read `AGENTS.md` and shared briefs guidance. Own the Build and Verify code
needed to carry the captured snapshot through approval and execution. Parent
owns Iroh acceptance and the fake ACP scenario.

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/missions/build/preview.blood` | Start with `confirm_verification_worktree`. Reuse the verified native capture path for digest comparison and preserve the Rust reservation path. |
| `apps/host-blood/src/missions/specify/references.blood` | `capture_mission_worktree_check` checks the detached Blood Specify draft and pins the exact bytes. |
| `apps/host/src/missions/build/` and `apps/host/src/missions/verify/check.rs` | Compare review, freeze and execution behavior. |
| `apps/host-blood/tests/specification_save.py` | The parent fixture already produces real check bytes via fake ACP. |

Verify preview after Specify, rejection if bytes changed before approval,
and successful approval and Verify from frozen bytes after restart. Verify
both Build layouts as applicable. Preserve the existing protection for
inherited Rust Worktrees and fail closed on an invalid reservation. Report
any wiring required from the parent. This is Git, storage, and runner wiring
with no suitable typed translation input. Coordinate shared builds.
