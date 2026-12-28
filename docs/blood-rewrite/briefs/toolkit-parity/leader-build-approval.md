# Build Leader approval authority

Use `leader_approval_build_matches` in
`apps/host-blood/src/missions/specify/leader_approval.blood`. Compare
`approval_context`, `switch_mode` and the authority stamp in
`apps/host/src/missions/specify/bindings.rs`. Build the approval authority
check for an active Build Leader in Ask for Approval. Bind the exact turn,
Build version, takeover Project/Worktree and permission mode, and reuse
existing approval state primitives. Refuse retired owners, changed pins,
Verify/Merge fences and completed Mission writes.

Own the new module and adjacent tests. Leave shared live dispatch and
the wire fixture to integration. Keep existing Full Access behavior.
Prove exact grant, stale refusal and changed-mode refusal in disposable
fixtures. The starter is direct authority wiring. Parent compiles and
runs E2E. Follow the shared guide for Python.

## Live wiring

`RoleWebFetchRuntime.execute` allocates the durable script ID and
deadline. Pass those values into the Leader mutation dispatcher so its
lease names the existing script row and the wait uses the remaining
script budget. `ToolCall.call_id` is the Host-issued ordinal. Keep the
lease target bound to the exact takeover selector and underlying Project
ID. Close pending leases when the script settles.

After `ApprovalAdmission.Live` resolves a write, check the exact grant
again and execute only the approved mutation against that pinned mount.
`TakeoverAccess` currently reports an Ask for Approval mount as
read-only. Keep that default and grant write access only within the
approved call. Reacquire authority after a mode switch before deciding
whether the paused operation can proceed. Wire the generic approval route
to the Leader authority for scoped mode changes.

Extend the disposable Leader takeover fixture with Ask for Approval.
Observe the pending card, assert the checkout stays unchanged while it is
pending, and submit the decision through
`{"method":"POST","path":"/v1/codemode/approvals/<id>","body":{"decision":"approve_once"}}`.
Check the resulting patch and receipt, deny a second write, and replay the
decision without a second effect. Keep Full Access as a separate regression.
