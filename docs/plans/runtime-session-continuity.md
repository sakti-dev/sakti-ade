# Runtime session continuity and Resume All

## Problem Statement

In Project Onboarding, a simple follow-up can make the agent behave as if setup just started. Pi receives standing Sakti instructions, serialized prior exchanges, and the latest message together in one prompt. Project Onboarding starts a fresh Pi session on each turn, so the provider loses its native user, assistant, and tool history. The Context Inspector reflects the repeated input, which makes it difficult to distinguish what the user typed from what Sakti injected.

The Host already preserves native session state for some Captain and Worker paths. Recovery is uneven across other roles. Verify Retry and Resume All preserve the review and its conversation, while starting a new provider execution. Subagent transcripts retain partial replies, yet a transient interruption can lose the native investigation state. The current Resume All endpoint is scoped to a Mission. The old Client offered a workspace-wide notice with an explicit Resume All action.

The examined Onboarding run reached CodeDB readiness and completed with zero tool calls. A separate positive control produced tool calls through Pi, while the tested Kei selections returned text without calling the registered tool. Those observations establish the behavior of those probes. They leave the upstream cause and other models' behavior open.

## Solution

Preserve native runtime sessions across follow-ups and recoverable interruptions for Captain, Project Onboarding, Leader, Worker, Verify, subagents, and assessments. Use the runtime's native instruction channel when supported. Deliver standing instructions through one structured envelope when the runtime has only user-message input. Ordinary follow-ups carry the current user message. Keep kickoff instructions on the actual kickoff, and send changed turn context when needed.

When agent work is interrupted, a top-right workspace notice offers **Resume All** and **Dismiss**. Recovery starts only after an explicit action. Continue from the recorded session where safe, or seed a replacement once from trusted history and confirmed evidence. Explain any remaining blockers. [Architecture decision](../adr/0009-runtime-session-continuity.md)

## User Stories

1. As a user starting Project Onboarding, I want the agent to inspect the repository before summarizing it, so that setup starts from real evidence.
2. As a user whose repository already has AGENTS.md, I want the agent to read it and compare it with the source and development workflow, so that its recommendations reflect the current project.
3. As a user onboarding a Project, I want the agent to ask whether it understood the Project before proposing setup changes, so that I can correct its assumptions.
4. As a user reviewing setup, I want to discuss AGENTS.md, scripts, documentation organization, and skills for each phase, so that Sakti reflects my workflow.
5. As a user considering workflow skills, I want the choice to leave any phase without a required skill, so that I can decide how prescriptive setup should be.
6. As a user sending a short follow-up, I want the agent to respond to what I just typed, so that I can ask a question or change direction naturally.
7. As a user chatting with an agent, I want earlier tool calls and responses to remain available in its native history, so that it can build on evidence it already has.
8. As a user sending multiple messages, I want Sakti to reuse standing instructions, so that the conversation stays concise.
9. As a user chatting after a change in role, scope, or tools, I want the agent to receive the updated instructions, so that it acts within the current phase and permissions.
10. As a user opening the Context Inspector, I want to see my actual message and inspect the effective Sakti instructions separately, so that I can tell what the adapter sent.
11. As a user debugging a runtime, I want to see when instructions were delivered or refreshed, so that I can distinguish the active instructions from old captures.
12. As a user with a long conversation, I want the runtime to compact where supported, so that I can continue after reaching context limits.
13. As a user of a runtime that reports compaction, I want Sakti to restore fallback instructions when needed, so that the role still has its guidance.
14. As a user of a runtime that compacts silently, I want Sakti to use comparable context totals as a fallback, so that context loss can be detected without a notification.
15. As a user switching models or Harnesses, I want the chat and relevant prior decisions to carry forward, so that I can continue in the same place.
16. As a user returning to a previous model, I want it to see decisions made since the switch, so that it doesn't pick up from a stale conversation.
17. As a user coming back after a Host restart, I want completed replies and partial progress available, so that I can review what happened before resuming.
18. As a user with interrupted agent work, I want one workspace notice, so that I can resume eligible runs without opening each Mission.
19. As a user who wants to wait, I want Dismiss to leave runs paused and give me a way to find the recovery action again, so that I control when work resumes.
20. As a user who manually stopped a Worker, I want Resume All to respect that stop, so that the Worker stays paused until I act on it.
21. As a user whose provider recovered from a temporary failure, I want the same logical run to continue, so that I keep its task and progress.
22. As a user who has to sign in or switch models, I want the affected run to show the reason, so that other eligible work can resume independently.
23. As a user with an outstanding approval, I want recovery to keep it pending, so that resuming work cannot grant permission or approve a phase change.
24. As a user retrying a request after a lost response, I want recovery to be idempotent, so that the Host cannot start the same run twice.
25. As a user of a Worker that already completed a tool action, I want the Host to retain its receipt, so that recovery cannot repeat the side effect.
26. As a user following a Leader across phases, I want the Mission conversation to stay continuous, so that I can revisit decisions in Build, In Review, or Done.
27. As a user reviewing an unchanged candidate, I want Verify to resume the interrupted review, so that it can finish the investigation it started.
28. As a user reviewing a changed candidate, I want a fresh independent review of the new evidence, so that an earlier verdict cannot certify another result.
29. As a user following a subagent, I want its interrupted run to keep the same task and transcript when it resumes, so that I can follow the full investigation.
30. As a user following an assessment, I want recovery to preserve valid progress for the exact inputs, so that a temporary failure does not discard evidence or publish a stale result.
31. As a user whose native session cannot be recovered, I want Sakti to explain how the current run continued, so that I can tell whether it resumed natively or started a replacement session.

## Implementation Decisions

- The Host conversation and logical role run are durable. A provider session and a dispatch attempt have separate identities. Resume All may create a new dispatch attempt while preserving the same logical run, transcript, and authorized work.
- Reuse Captain and Worker checkpoints, existing provider adapters, the Host's dispatch evidence, and existing tool receipts. Introduce shared session behavior alongside existing callers. Move each role to it through a verifiable slice. Retire redundant prompt assembly after the scoped callers move.
- Bind a checkpoint to the owning conversation or run, provider and account, model compatibility, workspace, role authority, pinned inputs, and last covered conversation position. A checkpoint cannot grant permission. Revalidate effective authority and attach a current Host grant at dispatch. A change in phase, tools, skills, or scope uses current instructions and policy through a supported update or a validated replacement session.
- Prefer Pi's verified native system prompt channel and Codex's verified developer instruction channel. Prove the actual runtime receives them using adapter fixtures and a bounded live check. Reapplying native launch configuration when reopening a provider process is distinct from sending standing instructions again as user text.
- For ACP routes where no native channel is verified, send one escaped envelope with identifiable boundaries for standing instructions and the actual user message. Attach it to one provider prompt. Store what instruction revision was applied and when the adapter accepted the dispatch. Ordinary follow-ups in the same compatible session send raw user text, plus a turn-context block only when its content changes.
- Keep Project Onboarding research in the kickoff. Preserve the Host check that distinguishes repository evidence from a tool-free kickoff reply. Ask the user to confirm the Project understanding, discuss concrete setup choices and skills, and get confirmation before making the agreed edits available for the existing completion gate.
- A replacement session receives current instructions and bounded completed exchanges or relevant verified evidence once. Keep unresolved partial outputs identifiable and exclude them from claims of success. Do not reuse a stale session after an A → B → A switch if it is missing later decisions. Reconcile ambiguous dispatch before replacing or retrying a session.
- Enable runtime compaction for verified, persistent routes. Prefer explicit compaction notifications. In XML fallback sessions with no notification, a sharp drop in comparable context totals can mark instructions for one refresh. Compare the same session and measurement basis, account for cache reads according to provider semantics, and skip incomparable or missing samples. Repeated observations of the same compaction cannot cause repeated injections. Preserve native system or developer instructions through their verified lifecycle.
- Use the existing chat and Context Inspector. Keep actual user messages visible and mark instruction delivery, replacement seeding, and changed turn context separately. Preserve raw adapter input as inspectable evidence and identify its origin and boundaries. Do not add a new Verify chat surface for this change.
- Expose recoverable work at workspace scope. Show Resume All and Dismiss in the top-right notice. Show recoverable work independently of the selected Project or Mission. Dismissing the notice changes its visibility only, and recovery remains reachable.
- A Host restart, disconnect, timeout, or temporary provider failure can make an active run eligible. User-stopped, cancelled, completed, and superseded runs stay unchanged. Auth, model, permission, or approval blockers stay visible with their required action.
- Resume All reconciles each run against the currently authorized state and reports outcomes independently. Duplicate clicks, reloads, and lost responses must not create new launches. Reattach to a confirmed live turn, resume from a verified inactive boundary, or seed a safe replacement once. With unknown dispatch or unresolved external effects, retain the hold. Never repeat a confirmed side effect, silently change scope, or approve a new phase or merge.
- A Verify review remains independent from Build. Resume the same verifier only against the same approved specification and pinned review snapshot. A new candidate gets a fresh review. Preserve the same assignment and owning grant when resuming a subagent or assessment. An old result cannot publish to a superseded parent or candidate.

## Testing Decisions

- Use the assembled Host HTTP and chat-stream interfaces with recording provider peers as the main seam. Drive actual user and recovery actions and observe the request, persisted turn, activity, and effects. Keep assertions on externally visible behavior and provider frames, independent of internal storage layout.
- Use one shared conformance matrix across Pi RPC, Codex app-server, and Vibe ACP. Exercise kickoff, native roles or one-shot XML delivery, plain follow-up, cold restart, instruction changes, model/route switches, compaction, lost responses, and fresh grant attachment. Separate unsupported behavior from an unexpected failure.
- At the same Host seam, exercise simultaneous eligible and blocked runs, Dismiss and reopen, repeated Resume All, already accepted dispatch, confirmed side effects, stale assignments, manually stopped Workers, frozen Verify inputs, and invalidated parent ownership. Use real temporary repositories and the existing Verify and Worker recovery fixtures where they improve fidelity.
- Use the actual NSH Client with a deterministic Host fixture for the workspace notice and Context Inspector. Verify the notice affordances, durable state after reopening, clean user-message display, visible tool activity, and partial success when some runs remain blocked.
- Run bounded live acceptance with representative configured, tool-capable models. Verify real role placement or envelope shape, a repository inspection tool call, a normal follow-up, and continued use of the correct history after a Host restart. Do not count one model's refusal as proof about all providers using that route. Keep live verification and offline conformance results separate.

## Out of Scope

- Implementing another provider's API, changing installed provider binaries, or requiring a particular third-party model.
- Adding Antigravity coverage in the current milestone.
- Multi-Host sync, remote Runner changes, new agent roles, or a dedicated Verify chat UI.
- Changing worktree ownership, permissions, tool authority, phase gates, or Merge approval to enable recovery.
- Restoring a provider session or instructions that were never captured in historical turns.

## Further Notes

Pi Project Onboarding is the first tracer bullet. The acceptance scenario opens onboarding in a temporary Git Project, shows real inspection activity, sends a short follow-up in the same native session, and verifies the captured prompt boundaries. Resume All can then extend that path to interruption and mixed runtime outcomes.

Related behavior and prior decisions are documented in [shared provider adapters](shared-provider-adapters.md), the [product model](../architecture/product-model.md), and the [wire contract](../architecture/protocol.md).
