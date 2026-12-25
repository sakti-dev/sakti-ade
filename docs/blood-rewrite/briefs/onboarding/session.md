# Onboarding state and conversation

Port `prepare → start → message` for one registered Project. Own the Blood
Onboarding coordinator under `apps/host-blood/src/projects/onboarding/` and
its module tests under `__test__/`. The checkout review worker owns the
separate review implementation. Use the shared Onboarding state interface
published by the integration owner.

[Shared Onboarding interfaces](../../ONBOARDING-INTERFACES.md)

## Work and acceptance

1. Start with a fake registry, store, and agent. Prepare twice for the same
   Project and assert that both return the same Setup Mission. Missing
   Projects and unavailable default agents must fail before creating a
   Mission.
2. Accept Start once, persist before running the agent, then accept a
   follow-up Message in the same conversation. Reuse the Agent Adapter
   and journal seams where their contracts fit. Snapshot the effective
   selection and permission mode. Preserve pending reviews across selection
   changes.
3. Verify live deltas, terminal state, and recovery after reopening the
   store. Include an interrupted run with partial text. Use fresh fake
   agent runs with eligible completed history. Native session resumption
   and Code Mode grants require separate verification.
4. Report the functions and errors the transport must wire. Treat legacy
   tokens as preflight metadata. Refuse `commit_existing:true` and leave
   Git mutation to the explicit reviewed action.

References: [Onboarding implementation](../../../../apps/host/src/projects/onboarding/) ·
[Onboarding contract](../../../architecture/protocol.md#project-onboarding) ·
[Agent and journal interfaces](../../INTERFACES.md)
