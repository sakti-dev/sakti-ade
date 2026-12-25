# Code Mode workspace and first Specify review

Start from an approved, single-Project delivery Mission on the migrated
Host schema. Use a real Host-owned worktree. A fake ACP peer discovers
Code Mode, calls it, and reads back the tool result. The script reads
repository context, writes a spec document inside the worktree, and
proposes the matching revision. A separate Iroh client reads the review,
reconnects after restart, and explicitly confirms that revision. Build
execution is a later slice.

Read the [worker workflow](../README.md) and your assigned brief. Implement
against the linked Blood services with fakes until the integration owner
connects the concrete layers.

For a translator pass, look for
`.agents/skills/blood-anything/scripts/ba.py` from the Git repository root,
then use the [Blood Anything workflow](../README.md#how-to-use-blood-anything).
That directory is Git-ignored. If the worker checkout lacks it, record
that in the handoff and use the Rust references in the brief.

| Assignment | First check | Shared contract |
| --- | --- | --- |
| [ACP bridge](acp.md) | One fake provider discovers a tool and gets a correlated script reply. | [ProviderCodeMode](../../../../apps/host-blood/src/toolkits/codemode/provider_contract.blood) |
| [Workspace tools](workspace.md) | One allowed worktree read and one rejected path outside the mount. | [Files and Access](../../../../apps/host-blood/src/toolkits/workspace/contract.blood) |
| [Specify lifecycle](lifecycle.md) | A repeated turn request reopens its saved queued turn. | [Specify](../../../../apps/host-blood/src/missions/specify/contract.blood) |
| [Iroh](iroh.md) | First turn returns 202 and its replay returns 200. | [Specify](../../../../apps/host-blood/src/missions/specify/contract.blood) |

## Integration boundaries

The integration owner wires the existing Psychoscript runtime, the
provider adapter, the approved Mission's worktree, the scoped dispatcher,
and Iroh. Shared contracts, migration metadata, dependency pins, FFI
entry points, and the combined parity harness belong to integration.
The lifecycle worker can draft a scoped migration when existing tables
are insufficient. Report the required schema changes at handoff.

Run scope comes from the current provider turn. The script can request a
Project and a relative path. The Host resolves the Project from the
Mission and rechecks the attempt and permissions before effects. Use
`workspace.read_text`, `workspace.search_text`, `workspace.write_text`
and `specify.propose` as the first granted catalog. Use the existing
dotted-name mapping for JavaScript bindings. Keep review confirmation on
the client-facing coordinator path.

For this slice, a trusted test fixture provides the already-approved
delivery Mission and its Project association. The Host provisions the
worktree and fake ACP does the file edit through the Host tool. The test
harness can seed the original repository and migrated database.

## Acceptance

1. From a separate Iroh client, submit a Specify turn and replay the same
   request without a second launch.
2. Let fake ACP discover and invoke Code Mode. Run actual JavaScript and
   use the three scoped workspace tools to find, read, and write files.
   Block an out-of-scope Project or path and reject a stale attempt.
3. Save a proposed revision with its bounded spec and deliverables. Verify
   the edit in the Mission worktree and the original checkout on disk.
4. Restart. Read the same revision and resume activity from the last
   applied cursor. Reject a stale approval, then confirm the exact
   saved revision. Approval replay returns the same result.

Use the [Rust Leader contract](../../../architecture/protocol.md#mission-leader-messages)
as the wire reference. For fields beyond this slice, report gaps at
handoff so the integration owner can track them.

## Dispatch

> Read `docs/blood-rewrite/briefs/specify/<assignment>.md` and its shared links.
> Batch the first reads, run the first focused check early, then iterate.
> Use Forge for Rust. Report checks and handoff.

Retry one lane after the provider's cooldown if it reports HTTP 429.
The integration owner staggers starts and reserves one shared-checkout
verification runner.
