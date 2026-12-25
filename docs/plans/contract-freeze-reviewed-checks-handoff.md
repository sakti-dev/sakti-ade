# T3 Code worker briefs for reviewed Contract Freeze checks

The parent diagnoses, defines the contracts, dispatches, reviews and runs the builds. The worker implements the named slice. Shared contract and acceptance matrix: [implementation plan](contract-freeze-reviewed-checks.md). Planning base `60e8b920`.

## Dispatch limits

- Fresh Pi threads, model **Wireloop GLM 5.4**. Resolve the exact model from the catalog before sending work. Pass only the relevant brief and its shared contract excerpt into each new context. Use the named files as entry points.
- Parallelize only disjoint file ownership. Use at most three workers. Every brief gives one test seam and explicit out-of-scope files. Parent owns any shared file not explicitly listed.
- Start editing after reading the named functions. Send a first progress update within five minutes that names the first file and change. If a prerequisite blocks the first edit or remains unresolved after ten minutes, report the exact symbol and blocker to the parent. Parent takes over or re-scopes a worker with no usable patch after about fifteen minutes. Time limits are handoff checkpoints, not a reason to skip a guard.
- **MANDATORY:** workers run no builds, tests, Clippy or nested agents. Parent runs only documented Forge/NSH commands, one compile/test job at a time, max two build and two test jobs. Workers may run `git diff --check`. No commits, pushes or production DB operations.
- Handoff result in under 200 words: files changed, behavior implemented, tests added, exact blocker if any. If a file outside ownership needs a change, report the requested function and expected behavior. Parent edits it.

## Parent prework

Own `crates/protocol/src/specify.rs`, `contracts/specify.ts`, `apps/host/reylo/schema.sql`, and one new migration. Freeze the source and preview shapes in the plan, add the immutable snapshot table and authorization digest field, and update initialization sites for path-only values. Confirm the exact FK syntax against `specify_revisions`. Use the repo's Rust, TDD and NSH skills where applicable. Publish those interfaces to the workers as the base for both waves.

## Wave 1

### A. Capture and persistence

**Entry points:** `specify/references.rs` (`capture_proposal`, `capture`, `Captured::persist`), `build/early.rs` (early reservation), and `build/prepare.rs` (registration and identity). All paths under `apps/host/src/missions/`.

**Own:** `specify/references.rs`, `build/early.rs`, `apps/host/tests/specify_service.rs`. Ask the parent to add any required exports in module files.

1. Expose a Host-internal read-only accessor for the verified early Mission worktree. Bind Mission and Project IDs, location and directory stamp, branch and pinned HEAD using the existing reservation. Reuse the safe bounded reader by directory FD. Never take a root from the model or use the registered checkout root as a substitute.
2. Stage explicit captures, inherit only identical prior check configuration, save source bytes and SHA-256 in the revision transaction. Keep the normal editor save and proposal behavior. For an explicit check-path change, fail closed until a valid new snapshot exists.
3. Return typed snapshot metadata and text through the existing revision preview serializer. Keep Markdown reference handling independent.
4. Test the capture seam with a script absent from base, two different files at the same relative path, and rejection of a symlink. Verify persisted bytes and revision on replay. Do not edit approval, Client, prompts, or runner files.

### B. Client and Leader guidance

**Entry points:** `SpecifyPanel.tsx` (`planApprovalBlocker`, document tab callback), `OrchestrationPlan.tsx`, and live Specify prompts.

**Own:** `apps/client/src/domains/mission/{orchestration,specify}/` only as needed for this feature, and `crates/runtime-contract/prompts/{roles/specify.md,tools/leader/specify-propose.md,tools/leader/specify-submit.md}` plus matching prompt fixture.

1. Consume the optional preview snapshot from the shared contract. Use existing document tab UI to display exact captured text. Include source and path in the approval preview. Preserve existing missing-check and unavailable states and all mode choices.
2. Teach Leader to use a suitable base script when present or author a focused script in the Mission worktree, stage via the explicit source, wait for saved revision, and resubmit. Explain reinvocation when the file changes before approval. Preserve existing references and approval ownership.
3. Add a Client fixture test of opening the captured script and seeing the unavailable state until a usable reviewed check exists. Update the named prompt golden fixture. Do not edit Host Rust, schema, or wire types owned by the parent.

## Wave 2

Start after Wave 1 capture semantics and shared types settle. Parent provides the snapshot loader signature and tests boundaries before dispatch.

### C. Readiness and approval

**Own:** `apps/host/src/missions/build/{approval.rs,git.rs,http.rs}`, `apps/host/src/missions/specify/{bindings.rs,http.rs}`, and `apps/host/tests/work_slice_host_e2e.rs`.

1. Validate either source through the same readiness decision for submit feedback, GET and POST. For drafted checks, resolve the exact revision and snapshot. Compare the current Mission-owned source against the digest before approval. Inside the existing gate CAS, bind the snapshot digest to the authorized Build and reject cross-revision or cross-Project rows.
2. Give Leader an actionable blocker while preserving staged previews and other modes. Keep idempotent replay ahead of fresh preflight checks.
3. Add HTTP regression for acceptance without moving the base, relevant source mutation before approval, and zero authorization rows on rejection. Do not edit snapshot capture, Client, or execution files.

### D. Freeze and Verify execution

**Own:** `apps/host/src/missions/build/freeze.rs`, `apps/host/src/missions/verify/{check.rs,review.rs,recovery.rs,tests/}`. Tell the parent if a separate consumer needs an update.

1. Resolve approved checks for exact Build/Project/revision. Use the legacy pinned-base reader for path-only; use strictly verified snapshot bytes for worktree source. Never load the current worktree as execution authority.
2. Reuse the existing sandbox and candidate plumbing. Carry digest through drafted-script receipts and validate it on replay and recovery. Defend against substituted bytes, wrong Project or candidate, timeout, and check failures. Share source resolution with final Verify.
3. Exercise exact bytes after post-approval mutation, corruption and receipt mismatch in the nearest existing check/freeze test seam. Preserve all current freeze and Worker admission gates. Do not edit approval, snapshot capture, Git path helpers, or UI.

## Parent integration gate

Review for drift against the shared contract and execute the plan's commands. Confine fixes to failing test seams. Report what was proven by a controlled Git fixture, what was proven through the sandbox, and any check that could not run in the available environment. Keep all implementation and external dispatch pending until the user asks to proceed.
