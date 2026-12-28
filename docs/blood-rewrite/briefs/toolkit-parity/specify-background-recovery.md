# Specify background subagent recovery

Use `sgr_pre_offer_state` in `apps/host-blood/src/transport/workspace_recovery_subagent.blood`
as the in-place starter. Compare the Rust background recovery and exact
authority in `apps/host/src/toolkits/subagents/recovery.rs`. Trace the
Blood Specify background admission and scheduler in `leader_background.blood`.
Cover restart with saved Specify authority and child assignment, refused
foreign or stale parent pins, and a single durable replacement claim only
when the saved witness and absence of effects are both verified. Keep
existing worker/Captain/subagent refusal behavior.

Own the recovery module and adjacent focused tests. Report any scheduler
or native provider dependency to integration. Do not manufacture a native
witness or wire the native Pi launcher. Parent owns compilation and Iroh
E2E. The starter is direct stateful wiring. Follow the shared Python guide.
