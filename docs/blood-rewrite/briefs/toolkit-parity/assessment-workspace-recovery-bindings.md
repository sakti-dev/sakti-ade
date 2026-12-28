# Assessment workspace recovery bindings

The live Worker recovery scheduler and original Assessment are verified in
`f72092fe`. Bind the existing Assessment recovery contract in
`src/toolkits/codemode/assessment_recovery.blood` to the public Workspace
recovery scope. The current placeholder is in
`src/transport/workspace_recovery_roles.blood`. Compose the existing Worker
and Merge owner authority rather than duplicating database checks.

Compare the Rust Assessment scope and Pi witness check. Preserve blocked
reasons and exact request replay. Require a real pre-offer witness before
committing a successor. Where native proof or launch is still unavailable,
surface the specific limitation and keep that attempt blocked. Exercise
discovery and resume with focused fake-verifier tests. Leave the subagent
lane and native scheduler untouched. Parent runs Iroh acceptance.
The existing recovery functions are the starter for this composition.
