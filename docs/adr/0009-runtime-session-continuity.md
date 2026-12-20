# Preserve runtime sessions and require explicit recovery

Sakti stores conversations independently of runtime sessions. Preserve a runtime session across turns and interruptions when its assignment, evidence and permissions still match. This applies to Captain, Project Onboarding, Leader, Worker, Verify, subagents and assessments. A new Verify evidence snapshot gets a fresh reviewer session to preserve the independence of its verdict.

## Instruction delivery

Use native system or developer instructions where supported. Otherwise include standing instructions in one structured user-message envelope. Send those instructions at session creation and refresh them when they change or when compaction may have discarded the envelope. Prefer explicit compaction events. Use sharp drops in comparable context totals, including cached tokens where reported separately, as a fallback signal. Keep kickoff directives in the kickoff turn and attach turn-local context only when it changes.

On session replacement, seed the new session once with relevant completed exchanges and confirmed evidence. Follow-up turns use the active session history and carry the current user message. Normal chat shows the user's actual text. The Context Inspector exposes when and how instructions were delivered.

## Recovery

Show a top-right workspace notice when work can recover from a Host restart, disconnect, timeout, or temporary provider failure. Keep the work paused until the user chooses **Resume All**. Dismissing the notice leaves work paused, and manually stopped or cancelled runs stay stopped. If a run needs sign-in, a model change, or an approval, show the specific blocker and keep it available for recovery once the user resolves it.

Revalidate the recorded assignment, permissions and evidence before continuing. Recover provider state and reconcile previously dispatched operations before retrying them. Preserve partial output and confirmed tool receipts. Repeated clicks or reconnects must reuse the existing recovery request for the same run. A phase transition, approval, or merge still requires its own authority.
