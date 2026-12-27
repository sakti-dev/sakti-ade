# Background Explore scheduling

Read [live-runtime.md](live-runtime.md), the [worker guide](../README.md)
and AGENTS.md. Own new scheduler and restore files under
`apps/host-blood/src/toolkits/subagents/` and their tests. Parent owns
transport startup, runtime providers, shared builds and E2E.

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/toolkits/subagents/background_queue.blood` | `next_background_candidate` reads an admitted Explore child and its current assignment from the existing journal. This is a read, not a claim. |
| `apps/host-blood/src/toolkits/subagents/dispatch.blood` | Reuse `prepare_child` and `run_background`. Return `NotClaimed` on a lost claim without settling the attempt. |
| `apps/host-blood/src/toolkits/subagents/journal.blood` | Keep the journal's claim/settle compare-and-set and existing Rust-shaped schema. |
| `apps/host/src/toolkits/subagents/continuity.rs` | Follow background receipt, durable parent continuity, exact selection, pinned mounts, and replacement/cancellation checks. |

Implement `restore_background_job(path, candidate, parent_grant) ->
BackgroundJob`, failing with `DispatchError` using existing service
requirements where possible. The Host supplies a revalidated parent
grant and the existing provider configuration. Rebuild the prepared
job from saved arguments, then verify all frozen stamps, selection,
mounts and parent identities before offering it to the scheduler.
The restored job must use the selected candidate's child and attempt
IDs. Never re-admit it. Treat an invalid parent or grant shift as
stale. Add focused tests for a good restore, changed grant, and stale
candidate. Leave scheduler integration and provider-witness replacement
retry to their respective lanes. Report starter usefulness and gaps.

The parent will exercise the restored job through the Plan Exploration
fixture with disposable Git and fake ACP. Have Captain return while a
background Explore provider is held on a fixture gate. Observe one
running receipt and verify that replay returns the same child ID. Then
advance the Project checkout, release the child, and verify that it
reads its frozen commit and cannot select a Project outside its grant.
The completed child must be observable with the same attempt ID after
restart. Exercise interruption of an executing child separately from
an admitted child that has never been offered to a provider.
