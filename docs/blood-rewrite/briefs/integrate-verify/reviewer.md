# Read-only Verify review

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/missions/verify/contract.blood` | Implement `Reviewer.Acp` in `review.blood`. |
| `apps/host-blood/src/workers/run.blood` and `src/missions/specify/run.blood` under the Blood app | Reuse Adapter start, deadline, update loop, close. Use managed default selection and no tool binding. |
| `apps/host/src/missions/verify/{review,check,git}.rs` | Reference for review outcomes, frozen inputs and check prerequisites. |

Own only `verify/review.blood` and its colocated tests. Read
[the wave scope](README.md). Review the exact supplied specification and
patch, bind the prompt to the integrated commit, and keep ACP tool-free.
Use the configured adapter cwd, never a writable Mission or Worker mount.
Accumulate bounded text deltas and decode strict JSON with a documented
shape, either passing or changes requested with actionable findings.
A bad reply, exit, tool request or timeout returns a blocker, never pass.
Expose the JSON shape in the brief or this file for the parity fake peer.
The integration owner runs approved pinned-base checks in a separate
Bubblewrap adapter before calling the reviewer and persists the outcome.

First test: fake Adapter completes a passing verdict and an invalid reply
produces a blocker. The integration owner runs the focused Blood test.
Do not edit contracts or shared files.
