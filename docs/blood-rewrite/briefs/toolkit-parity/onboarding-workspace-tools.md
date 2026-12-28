# Onboarding Workspace read tools

Implement the four Rust Onboarding Workspace reads declared in
`apps/host/src/toolkits/codemode/roles.rs`. Extend the in-place
`onboarding_workspace_read_tools` starter and wire it to the normal
Onboarding grant and dispatcher. Scope reads to the exact active attempt
and its reopened managed draft. Reuse Worker scan and anchored read
implementations where their behavior matches. Preserve existing
Onboarding tool behavior and the foreign Project refusal.

Own `apps/host-blood/src/projects/onboarding/workspace_tools.blood`, the
dispatcher in `managed.blood`, and its Onboarding grant wiring in
`src/transport/onboarding_wire.blood`. Coordinate shared interfaces with
the parent. This is service composition over existing Blood scan code.
The parent owns all verification, fixture edits, and E2E. Do not build,
run tests, write fixtures, or perform verification.
