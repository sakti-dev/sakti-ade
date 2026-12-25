# Mission foundation and managed Onboarding

Move the existing Onboarding end-to-end flow onto a Mission and draft
worktree owned by the Blood Host. A fake ACP process submits JavaScript
that runs in Psychoscript and stages a review through `onboarding.ready`.
A separate Iroh client reviews and approves the draft, restarts the Host,
then applies it. Use a disposable database and Git repository.

Read the [worker workflow](../README.md), [Onboarding interfaces](../../ONBOARDING-INTERFACES.md),
and your assigned brief. Start with fakes at the shared Blood service
boundaries linked below.

| Assignment | First runnable check |
| --- | --- |
| [Mission storage](mission-storage.md) | Prepare twice on a migrated database and reopen the same Mission. |
| [Managed worktree](worktree.md) | Create and reopen a detached draft in a disposable repository. |
| [Code Mode and Psychoscript](codemode.md) | Run an awaited host binding entirely in the pinned Blood runtime. |
| [Iroh projections](iroh.md) | Encode a Mission read from a fake store and exercise it through dispatch. |

## Handoff boundaries

- **Storage** provides Mission/session reads, a stable draft identity,
  the current review and confirmation, and a durable completion result.
  Turn writes retain atomic transcript and journal updates.
- **Worktree** provisions and reopens a draft from trusted Host inputs.
  It provides Git preflight, review capture, and application for the
  coordinator. Its private paths stay within the Host.
- **Code Mode** runs a script with a Host-issued catalog. A scoped
  `onboarding.ready` call hands validated intent to the coordinator, which
  binds it to the active Mission and attempt and records the review.
- **Iroh** projects coordinator and read-service results. Confirmation is
  a separate client action. Completion accepts the current attempt and
  resolves approval from saved Host state.

The integration owner owns shared types, package pins, the ACP adapter,
the Iroh entry points, and the combined test. Coordinate changes to an
existing contract before editing a shared file. Use the [managed Mission and worktree services](../../../../apps/host-blood/src/projects/onboarding/managed_contract.blood)
and [Code Mode services](../../../../apps/host-blood/src/toolkits/codemode/contract.blood).
The existing Onboarding Store and Review services still cover turn writes
and Git review. `MissionStore.stage_review` validates the active attempt
atomically. The coordinator records approval against the saved proposal.
`ToolReply.result_json` contains a JSON result or error object, depending
on `ok`. Supply the dispatcher and cancellation services on the runtime
layer. The integration owner handles the dependency pin.

## Combined acceptance

1. Register a temporary Git checkout and prepare twice. Read the same
   Setup Mission and verify that the Host created its draft.
2. Start with fake ACP. Run real JavaScript in the Psychoscript helper,
   invoke `onboarding.ready`, and fetch the reviewed diff over Iroh.
3. Reject completion without approval and reject stale IDs. Confirm the
   exact proposal, verify the Project checkout is unchanged, and restart
   the Host.
4. Replay activity from a saved cursor. Complete the confirmed proposal
   twice and verify the same commit OID in both replies and on disk.
5. Exercise helper timeout cleanup and reject a stale tool call without
   staging a review. Use fake ACP for all checks in this wave.

## Short dispatch prompt

> Read `docs/blood-rewrite/briefs/mission-foundation/<assignment>.md` and its
> shared links. Run the first check early, then implement the assigned
> slice. Report paths, checks, and integration gaps.
