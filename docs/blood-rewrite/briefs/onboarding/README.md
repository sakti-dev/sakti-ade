# Project Onboarding wave

Deliver one Project Onboarding flow over Iroh. A separate client prepares a
Project, starts setup, receives live output, reconnects to the saved
conversation, reviews a draft diff, and explicitly confirms the reviewed
action. Use temporary Git repositories, a disposable database, and fake ACP
for the combined test. Track outcomes against the [Rust contract](../../../architecture/protocol.md#project-onboarding).

| Brief | Parallel starting point |
| --- | --- |
| [Database and recovery](storage.md) | Reproduce the saved writer failure on a fixture and make the migration test pass. |
| [Onboarding state and conversation](session.md) | Test one Project reopening the same Mission using fake storage and an agent. |
| [Checkout review and approval](review.md) | Use a temporary Git repo to capture a review and reject a stale confirmation. |
| [Vibe readiness and Iroh contract](vibe-ui.md) | Exercise the current adapter with fake ACP and draft the UI exchange sequence. |

The integration owner maintains the [Onboarding interfaces](../../ONBOARDING-INTERFACES.md)
for the session and review implementations. The contracts define which
operations change state, the exact fields returned, and the errors for a stale
attempt. The owner wires Iroh routing and runs the combined checks. Workers
can exercise their own module with fixtures while other adapters are under
development. The wave has a maximum of four workers.

Use the [shared worker guidance](../README.md). For a short dispatch message:

> Read `docs/blood-rewrite/briefs/README.md` and
> `docs/blood-rewrite/briefs/onboarding/<assignment>.md`.
> Implement the assigned slice, check one behavior early, and report the handoff.
