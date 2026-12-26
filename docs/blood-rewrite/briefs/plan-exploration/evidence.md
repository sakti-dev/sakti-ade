# Pinned Project evidence and tools

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/plan/exploration_contract.blood` | Implement `ExplorationEvidence.Git(pins: Vec<EvidencePin>)` and `ExplorationTools` as a Code Mode ToolDispatcher. |
| `apps/host-blood/src/plan/exploration_evidence.blood` | Keep the in-place `fair_shares` algorithm for initial excerpt bytes. |
| `.scratch/blood-rewrite/plan-exploration/typed/{port.blood,translation.json}` | Generated budget logic, adapted into readable Blood in the target module. |
| `apps/host/src/plan/explore.rs::evidence`, `apps/host/src/projects/git.rs` | Candidate, size, UTF-8, and total budget behavior. |
| `apps/host-blood/src/missions/specify/run.blood`, `missions/verify/check.blood`, `toolkits/workspace/paths.blood` | Dispatcher pattern, pinned blob reads, and path guards. |

Own `plan/exploration_evidence.blood` and
`plan/__test__/exploration_evidence_tests.blood`. Read Git objects under
the pinned commit with fixed command arguments. Never read the current
worktree for evidence. Refuse traversal, absolute paths, control bytes,
symlinks/submodules, binary content, oversized files, unknown Projects,
and a checkout whose identity no longer matches. Bound listings and
provider output, inspect object type and size before reading, and keep
commit and path selection separate from command options. Search is
bounded path matching on the pinned tree. Initial excerpts select up to
four tracked text files per Project with 16 KiB per Project and 64 KiB
overall across Projects, respecting UTF-8 boundaries. Control scope is
provided by the parent's run grant and the private pin list.

Expose `workspace.read_text` and `workspace.search_text` with the same
arguments and reply shape as Specify. This layer exposes no write
capability and owns no transport or ACP state. First prove a tracked file
can still be read from the old pin after HEAD advances, and refuse an
out-of-scope project and symlink. Then test budget fairness.

Handoff: report focused checks and results, which generated behavior you
kept, what took the most iteration, and what example would have helped.
If there was no translated body, report the first runnable check that
unblocked the lane.
