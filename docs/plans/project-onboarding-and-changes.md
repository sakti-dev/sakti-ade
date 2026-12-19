# Conversational project onboarding and the Changes card

## Outcome

Starting project onboarding opens an Onboarding Mission and starts its first turn when a usable default agent is available. The agent researches the actual checkout, discusses what it learned, asks about workflow preferences, and proposes a concrete setup. The user confirms the final proposal before the agent can call the readiness tool. After that call succeeds, the chat shows the real file changes and a separate **Onboarding Ready** gate. **Complete** commits the reviewed setup if needed and merges it locally into the Project’s target branch.

This plan supersedes the apply-on-Complete behavior in the Onboarding section of [Workflow agent prompts](workflow-agent-prompts.md). The thread already has partial Changes card edits. Review those against this plan before continuing, especially anything that displays an unwritten draft as a file change.

## Phase 1 — Inspect and discuss the Project

1. Start from a recorded Project baseline. Detect existing staged, unstaged, and untracked changes before starting. Offer to keep them in the original checkout or commit them separately with the user’s approval. Keeping them leaves them outside the onboarding merge. If they affect the proposed setup or block the merge, explain the overlap and stop at the affected step until the user resolves it.
2. Give the agent repository inspection tools, the Project location and baseline, and an inventory of enabled managed skills. The kickoff asks for investigation and a conversation. The same brief applies when resuming a session or switching providers.
3. Read the existing `AGENTS.md` even when it looks complete. Inspect manifests and build configuration, entry points and module boundaries, representative implementations and tests, CI, scripts, and documentation. Use the source to verify what the repository does, how it is operated, and whether agent instructions still match it. Point to concrete paths and qualify uncertain findings.
4. Report what the agent thinks the Project is and how work gets done. Ask the user to confirm or correct that understanding. When recommendations depend on the correction, wait before presenting those recommendations.
5. Discuss actionable improvements. Examples include stale commands or architectural notes in `AGENTS.md`, duplicated guidance, missing scripts, or root Markdown files that could move into the Project’s `.sakti/reference/` directory. Name affected files and describe link or discoverability implications. Leave existing material in place unless the user approves the specific change.
6. Ask which skills should be required in each supported phase, with recommendations grounded in the Project and the installed, enabled catalog. Include Captain, Specify, Build, and Verify as applicable to the supported policy. Allow the user to keep existing choices, choose none, or select another available skill. Record preferences at Project scope and map the UI phase names to the actual role identifiers. Any shared Captain conversation receives Project-specific instructions only when it is working within that Project’s scope.

**Acceptance** — The first turn produces an evidence-backed conversation, even for a mature Project with an existing `AGENTS.md`. A session can span as many turns as needed. The agent can recommend keeping the Project as-is after investigating and discussing it.

## Phase 2 — Confirm the final plan and materialize it

1. The agent synthesizes one reviewable proposal in chat. It lists files to add, edit, move, or delete, the scripts to configure, required skills by phase, and items the user chose to leave alone. It asks whether that summary is correct.
2. Persist an explicit user confirmation tied to the current proposal revision. Use a small confirmation action attached to the summary so the Host can distinguish approval of the exact proposal from a reply to an earlier question. A correction or revised proposal invalidates the prior confirmation. A reconnect or provider restart preserves the confirmed revision. An assistant statement, old confirmation, or parsed final reply cannot advance the gate.
3. After confirmation, the Host materializes the exact edits submitted by the agent in the dedicated Onboarding Mission worktree. It accepts root Markdown, Markdown directly under `.sakti/reference/` and the typed Sakti script config. A change beyond the confirmed scope requires a revised summary and fresh confirmation.
4. The agent then calls a structured Sakti readiness tool. The Host checks the active Mission, worktree and baseline identity, confirmed proposal revision, eligible paths and actual Git state. Check managed configuration and role skill bindings against the existing validators. Record the reviewed result and its fingerprint as a single readiness transition. A repeated request for the same result is safe. If the worktree acquires further changes, the old readiness becomes stale and Complete cannot use it.
5. Support a confirmed no-change outcome. The agent can call the same readiness tool after the conversation and confirmation. The Host records the result without fabricating file changes.

**Acceptance** — The tool cannot make the Mission ready on turn one or before the current proposal is confirmed. After it succeeds, the worktree contains real files and Git can render their diff. An ordinary Markdown reply remains an ordinary chat message.

## Phase 3 — Show changes and complete onboarding

Use the approved [Changes card mockup](../../.dot/onboarding-changes-card-prototype.html) as the visual reference for the NSH component in all four locations. Preserve the compact header with the file icon, **Changes**, file count, and right-aligned **View diff ↗**. Below it, use one flat list of clickable rows with a status marker (`M`, `A`, `D`, or `R` for a confirmed rename), the file path, a readable status, and a trailing arrow. Keep the thin dividers and the mockup’s dark card surface. The full-list action opens the combined diff, and each row opens its file diff in a tab. Use separate Added and Deleted rows when Git does not identify a rename.

The timeline order is **agent summary → Changes card → Onboarding Ready**. Populate the card from the reviewed worktree and reuse the existing diff viewer. The completion gate sits immediately below as its own compact card with a single **Complete** action. If setup requires no file changes, the conversation and completion gate are enough.

**Onboarding Ready** shows the target branch and **Complete**. Complete rechecks the reviewed snapshot, commits only the approved onboarding changes that still need a commit, then fast-forwards the local target branch. If those changes are already committed on the Onboarding worktree and match the reviewed result, merge that commit. If the target already contains the reviewed result, finish without creating an empty commit. The target is the checked-out branch recorded at the start of onboarding. For a Project targeting `main`, start onboarding on `main`.

If the target moved, the merge conflicts, or the original checkout would overwrite user changes, surface the blocker in the conversation and keep the Onboarding Mission recoverable. Show Done only when the target contains the reviewed result and the Host records completion. Restarting or retrying after a successful commit or merge should recognize completed steps. Complete is a local Git operation.

## Phase 4 — Reuse the Changes card in three other places

| Place | Placement | Source of changes |
| --- | --- | --- |
| Worker chat | After the Worker’s implementation summary | That exact Worker attempt’s Git result. For a previous attempt, use its retained snapshot or report when it is unavailable. |
| Specify | Immediately before the specification approval gate | Actual changes to files saved for this specification revision. Existing linked references stay in the document list. A database-only revision or a reference attachment alone does not imply a file change. |
| Mission review | Immediately before the merge action | Combined changes for the candidate that passed Verify, across all Projects. Pin the diff to the active review’s recorded commit pairs. A later review or a stale candidate must never share the old merge action. |

Use the same flat file list, status markers, and diff actions in all four locations. Distinguish same-path files from different Projects. Preserve the existing activity tree for tool calls and thinking. Update the preview with representative file changes, a no-change setup, and an unavailable or stale result so the UI can be inspected without a provider.

## Phase 5 — Verify end to end

- Test first-turn behavior, corrections to the agent’s understanding, existing and missing setup files, disabled or missing skills, explicit confirmation of a revised summary, and rejection of a readiness call made before confirmation.
- Test keeping or separately committing pre-existing changes, stale reviewed worktrees, already-committed setup, no-op setup, merge conflicts, and restarting between commit and merge.
- Test each card’s order and diff navigation. Include same-path files across Projects, an old Worker attempt, unchanged Specify references, and replacement of a Verify candidate.
- Run Host tests with Forge and Client checks and tests with pinned NSH. Run a real Pi-driven onboarding Mission on a disposable checkout with an existing `AGENTS.md`. Confirm that the conversation continues across turns, Git shows the reviewed changes before Complete, and the target receives them only after Complete.
