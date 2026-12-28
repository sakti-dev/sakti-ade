# Build Leader pending approval snapshot

Port the durable pending approval reader used by Rust Specify conversation
activity. See `apps/host/src/conversations/activity/queries/get_turn_approval.sql`
and `apps/host/src/conversations/activity/mod.rs`. In Blood reuse
`ApprovalCard` and the existing row helpers in
`apps/host-blood/src/toolkits/codemode/approvals.blood`.

Expose the first pending approval as `turns[].activity.pending_approval`
through the existing Blood Mission conversation GET. Scope the lookup by
the exact Mission conversation, active turn, and Specify role. Preserve the
existing conversation fields and behavior when there is no pending receipt.
Add focused coverage for pending, resolved and foreign receipts.
Own the approval read and Specify response only. The parent owns Iroh E2E.
Approval event publication and session grants are separate work.
