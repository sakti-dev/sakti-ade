# Max Parallel with a reviewed Contract Freeze script

Planning base: `60e8b920`. Status: ready for implementation review.

## Problem and outcome

Max Parallel currently requires `verification_check.script` to resolve at the original Build base. A new interface may need a new check. Requiring that check to land on the default branch creates a dependency on unrelated work and invalidates the purpose of the pinned Mission base.

Allow the Leader to prepare a check in the existing Specify worktree, stage it with the specification, and show its exact source to the reviewer. One existing **Approve & Start Build** action authorizes the selected plan, revision, and script bytes together. Contract Freeze runs those approved bytes against the freeze candidate in the existing sandbox. Build still starts from the Mission's original base. Max Workers still wait for the freeze receipt.

Current entry points are [Specify capture](../../apps/host/src/missions/specify/references.rs), [Build approval](../../apps/host/src/missions/build/approval.rs), [Contract Freeze](../../apps/host/src/missions/build/freeze.rs), and [Verify runner](../../apps/host/src/missions/verify/check.rs). The existing Project worktree reference reader resolves the registered checkout. A Mission worktree has a separate reservation and identity.

## Proposed contract

- Legacy `verification_check: { "script": "scripts/check.sh" }` means the file at the pinned Build base. Keep old revisions, persisted authorizations, and replay compatible.
- New `verification_check: { "script": "scripts/check.sh", "source": "mission_worktree" }` asks the Host to capture a file from the exact Mission-owned Specify worktree. An omitted source uses the legacy path. Unknown sources fail decoding. Input contains no bytes, command, arguments, absolute path, or user-controlled digest.
- Reuse `VerificationCheck::is_valid`: ASCII portable repo-relative path, at most 256 bytes, no hidden or traversal components. Use the existing verification script ceiling of 16 KiB and bounded UTF-8 text validation. Require a regular file and non-empty content. Reuse safe directory-FD reads that reject symlink traversal and special files. Revalidate Mission reservation, Project registration, branch and worktree identity around capture.
- Persist a dedicated immutable row in `specify_verification_check_snapshots`: `(mission_id, revision, project_id, path, sha256, content)`. Key by Mission and revision, FK to `specify_revisions`. Match the existing Reylo schema and append-only migration convention. Avoid repurposing Markdown reference rows or their automatic materialization policy.
- Extend the existing specification revision preview response with optional `verification_check_snapshot: { project_id, path, sha256, text }`. Same revision-scoped read and authority as its document previews. Keep raw source in the explicit preview, while ordinary status/tool receipts use metadata and reason codes.
- The approved revision and Build ID already establish authority. For the new source, store the approved digest in a nullable `build_authorizations.verification_check_sha256` field in the existing approval transaction. A drafted check always needs both the revision snapshot and matching Build digest. Legacy checks retain the pinned-base lookup.
- Run the script from the reviewed snapshot. If Specify used a selective commit for reviewed Project files, include the reviewed script in that same commit and retain its executable bit. Build preparation still requires a clean worktree. The sandbox runs the stored bytes even if a later candidate changes or removes the file.

## Implementation sequence

### 1. Capture and review

Extend the Rust and TypeScript contracts. When `specify.propose` explicitly stages a worktree check, capture under the current Leader scope and persist the same bytes with the revision and references in the existing revision CAS. Keep the normal review and approval flow. A failed capture, changed reservation, or failed write leaves no partially saved revision.

An unrelated edit inherits the previous snapshot only when the check configuration is identical and the prior row matches; it must not re-read mutable bytes. Explicit replacement recaptures and requires a new revision even when the path is identical. Removal or a switch to pinned-base drops the snapshot for the new revision. The direct specification editor may preserve an existing draft check but cannot create or retarget one without capture. A blocked submit returns a specific reason and action. A worktree script that changed or disappeared before approval needs a fresh capture and review.

Show the captured check as a document row in the orchestration card, with path and source. Open exact snapshot text in an existing document tab and give the row a clear verification-check label. Reuse the existing blocker treatment and keep all three previews visible.

### 2. Authorize exact bytes

Extend the existing readiness paths in `specify.submit`, orchestration submission GET, and Build approval. Map missing capture, stale source, and invalid script to explicit blockers. Compare the current file with the captured digest before accepting the user's approval. Separately validate the authoritative revision/Project/path/bytes/digest in the authorization transaction and keep compare-and-set, replay, and duplicate-approval behavior intact. Treat the captured snapshot as the only executable authority after approval; edits after approval never substitute code.

A later default-branch movement does not change the Mission's pin or make a reviewed draft check stale. A change to the approved revision, submission, check file, or registered worktree is handled by the existing review boundary and the new explicit blockers.

### 3. Run and recover

Pass the resolved check source into `run_contract_freeze`, then into the existing isolated check runner. For the drafted source, read by exact approved Build and revision, rehash the bytes, and require the stored approval digest. Use the existing bounded scratch file, candidate checkout, offline sandbox, timeout and exit-code handling. The verified script is still separate from the candidate tree. Freeze failure never admits a Worker or publishes an unchecked freeze commit.

Use the same approved-source resolver for the final Verify baseline check. Receipt validation and reuse must bind the script source and digest as well as the exact candidate. Keep existing legacy receipts compatible; drafted checks must not accept a legacy receipt with no digest. Cover resume/restart and stale candidate or approval races. The existing single-Project limit stays in force.

### 4. Integrate and verify

The parent owns compilation and resolves cross-slice API mismatches. Run the focused builds sequentially:

```sh
nix develop -c fmt-check
nix develop -c test-host --test specify_service
nix develop -c test-host --test work_slice_host_e2e orchestration
nix develop -c test-host --bin sakti-host missions::verify::tests
nix develop -c test-host --bin sakti-host missions::build::freeze::tests
nix develop -c forge test --fast --locked -p sakti-runtime-contract --test prompt_builders --build-jobs 2 -j 2
nix develop -c nsh check apps/client
nix develop -c nsh test apps/client/src/domains/mission/specify/__tests__/Specify.test.tsx
```

Required regression scenarios:

| Scenario | Expected result |
| --- | --- |
| Script absent from base, present in Mission worktree | Capture, inspect, approve, and run the exact script without moving the base |
| Same path has different bytes in the registered checkout, base, and Mission worktree | Explicit source wins; no fallback between sources |
| Missing file, traversal, symlink, nonregular file, oversized bytes, or invalid UTF-8 | Actionable rejection, no persisted runnable draft |
| Unrelated revision edit, explicit recapture, rejected save | Inherit exact bytes, capture a new digest, or leave existing revision intact respectively |
| File changes between review and approval | Reject approval and ask for a newly reviewed snapshot |
| File changes after approval, Build restarts | Run the originally approved bytes; fail closed on missing or corrupted stored snapshot |
| Exact check fails or times out | Freeze stays unapproved and no matching Worker starts |
| Check passes against candidate and main advances independently | Freeze receipt binds the checked candidate and launched Workers keep the intended pin |
| Old path-only checks and old approvals | Existing behavior and receipt replay still work |
| Other modes and ordinary references | No new approval blocker or change to their existing document handling |

Out of scope: runtime-readiness queue, multi-Project verification, GitHub, merge changes, scheduling changes, permission expansion, sandbox redesign, and edits to the user's live Mission.

## Worker dispatch

Use [the T3 worker briefs](contract-freeze-reviewed-checks-handoff.md) in fresh Pi sessions with Wireloop GLM 5.4. Implement only after the plan is approved. Parent confirms the exact model ID from the catalog at dispatch and owns diagnosis, scope and verification.
