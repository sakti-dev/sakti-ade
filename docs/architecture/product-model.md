# Product model

This is the planned workflow after the Client–Host scaffold.

## Captain, Project Onboarding, and approval

**Captain** is global and available before the first Project exists. Through Host-enforced **Code Mode**, it can inspect registered Projects (or external local reference paths read-only), register an existing Git checkout, initialize or clone a repository (gated on user confirmation), open **Project Onboarding**, and launch read-only subagents. It selects relevant registered Projects for scoped exploration, names what it selected, and asks when the choice materially changes the scope. The user can restrict the scope.

**Project Onboarding** opens an isolated detached onboarding worktree immediately at the checkout's `HEAD` (asking naturally in chat how to handle any uncommitted main-checkout changes rather than blocking behind a pre-flight modal). The onboarding agent explores the repository through Code Mode, aligns with the user in chat, edits files directly inside the onboarding worktree, and calls a precondition-checked Transition Gate to present **Changes** and **Complete**. Completing Onboarding commits and integrates the reviewed setup into the target branch, removes the onboarding worktree, and records an LLM-authored handoff report that is injected lazily into Captain's next turn (hidden from chat UI).

A Mission proposal names the participating Projects and their base branches. One **Approve Mission** action approves the entire proposed scope. Adding a Project after approval requires the user to approve the expanded scope. One Mission can span several Projects when they share a specification and acceptance check. Independently deliverable proposals can belong to one Shared Goal, with separate approvals and progress links in Captain.

Captain hands the brief, findings, and constraints to the Mission. One continuous Mission **Leader** (sharing a single conversation history across Specify, Build, Conflict Recovery, and Done) settles the technical approach in **Specify** with Mission worktrees already prepared from turn 1 so specifications, ADRs, and worktree docs can be written and reviewed in **Changes** before **Approve to Build**. Decisions that change a Shared Goal across several Missions return to Captain.

## Execution

A Mission has one conversation, one continuous Leader, specification, lifecycle, and dependency graph. Each participating repository has its own Mission worktree (prepared at Specify entry), diff, and merge outcome. Every Work Slice that writes code targets one Project. The scheduler runs eligible slices as their dependencies complete and capacity is available.

All Sakti roles execute workspace, Git, CodeDB, subagent, shell, and workflow Transition Gate actions through Host-owned **Code Mode** (`sakti_codemode`), allowing Host-enforced **Permission Modes** (`Ask for approval`, `Accept edits`, `Full access`) to apply uniformly across Pi, Codex, and Mistral Vibe. In Build and Conflict Recovery, the Leader can also edit Mission worktrees and run scoped `bash` under the Mission's Permission Mode and per-Mission merge lock (supporting sequential execution, Contract Freeze before launching Workers, Worker takeover, and Conflict Recovery).

The Leader presents the specification for **Approve to Build**. The user approves the exact specification revision before the first Build can dispatch Workers. When the approval shows a Work Slice graph, the first Build starts from that graph.

Independent Work Slices can write in parallel within one Project. Each Worker attempt has its own worktree and branch. A writing slice satisfies a dependency once its result is integrated into the Project's Mission worktree. Failed attempts require an explicit retry. Interrupted attempts wait for **Resume All**. Dependent slices wait in either case, while independent slices can continue.

When the Host claims a new attempt, it pins the current commit of the Project's Mission branch after the prerequisites have been integrated. Resume All keeps the recorded attempt, commit, and worktree. The Host integrates one Worker result at a time into each Project's Mission worktree. If integration conflicts, it aborts that merge, retains the Work Slice's changes, and asks the Leader to resolve the conflict. Dependents wait for successful integration. Other eligible slices can continue.

The Host limits the total number of running Workers. When multiple Missions have ready slices, they take turns receiving free slots. Within a Mission, the scheduler follows the recorded slice order. A single Mission can fill all available slots when it is the only one with ready work. New ready work never preempts a running Worker.

Build offers Ask for approval, Accept edits, and Full access. Full access is the default, and Workers inherit their Mission's permission mode when they start. If a runtime cannot honor the chosen mode, the Host holds the Worker and gives the reason. Specify and Verify keep their own phase restrictions.

Granting more access applies to Workers when they next start or restart. Taking access away pauses Workers running with broader access. Their worktrees are preserved, and resumed Workers run under the new mode.

A Worker waiting for permission frees room for other work once the Host confirms it has paused before the requested action. The user can answer immediately. The Host saves the answer and schedules the same attempt to resume when there is room.

Pause keeps the Worker attempt and its worktree available to resume. Cancel ends the attempt and keeps its branch and worktree available for inspection. Unfinished changes stay in that worktree. Retrying a cancelled slice starts a fresh attempt, and the Leader can inspect the cancelled attempt's changes and decide what to reuse.

For a change shared by an API and a desktop app, the Leader defines the common contract during Specify. API and desktop implementation slices can then run in parallel. A shared acceptance check depends on both and tests their integration. The Project dock shows the same Mission under API and Desktop. Selecting a different repository in the Mission changes the diff and files in view.

## Review and merge

For each Project, the Mission diff shows integrated changes against the Build base and reports staged, unstaged, and untracked changes separately. It excludes ignored untracked files. Worker changes enter the Mission diff when they are integrated. Binary changes remain listed without file contents, and the Host marks truncated patches and incomplete file lists.

If the worktree changes during a diff read, the caller can retry. A confirmed worktree problem makes the diff unavailable and wakes the Leader once per incident. Diff reads never start or restart a Worker.

Before merging any Project, the Host rechecks all reviewed Mission commits and approved target branch tips. If a pin has changed, it stops before the first merge. The updated result must pass Verify and get fresh merge approval. The Host checks each remaining Project again before its merge, since a target can still move after the initial check.

The Host starts Verify automatically once all required Work Slices for the current Build are integrated and the Verify checks pass. If a check blocks the transition, the Mission stays in Build with the reason recorded. In Verify, a fresh read-only Adversarial Review checks the combined changes against the approved specification. A passing result opens **In Review**, where the user can request changes or approve merge.

When there are actionable findings, the Host gives them directly to the Mission's Leader. The Host validates and appends the Leader's repair slices as a new round of the same graph, preserving earlier slices and their outcomes. Repair rounds within the approved specification run automatically, and the Host starts Verify again after the required repairs are integrated. If a proposed repair changes the approved behavior, a shared contract, or the participating Projects, return to Specify for an updated revision and fresh user approval.

Verify records the approved specification revision and the exact Mission commit for every participating Project. Staged, unstaged, or non-ignored untracked changes in a Mission worktree block entry to Verify. The Host identifies the affected Project and leaves its files alone. A change to any recorded commit or to the approved specification requires a fresh review of the new result.

A crash, timeout, or authentication failure leaves the Mission in Verify with the reason recorded. If the Host stops during a review, Resume All rechecks the pinned inputs and starts a fresh review attempt when they still match. Changed inputs return the Mission to Build so the Host can pin the new result. Partial review output remains available for inspection and cannot serve as a verdict.

The Leader addresses actionable findings on each Build round. The loop pauses in Build when the same findings recur and the Leader has no new fix or evidence to try, or when the automatic round budget is exhausted. The Mission retains the findings, what the Leader tried, and what it needs to continue. The user can give direction or authorize another round. A passing review is required to enter In Review.

One **Merge** action starts the displayed sequence. Sakti checks repository readiness before merging, records each outcome, and stops at the first failure. If API merges and desktop conflicts, the API merge remains recorded and the Mission stays **In Review**. The Leader repairs the affected worktree through Conflict Recovery. A behavior-preserving repair runs the relevant checks before the user retries the failed repository. Changes to behavior or a shared contract return the Mission to combined Adversarial Review. **Done** requires all required merges and satisfaction of the shared acceptance criteria.

Before merging, a request for changes in Leader chat can add corrective Work Slices to the same Mission. An applied adjustment starts a new Build round and requires a fresh Verify pass before Merge. In **Done**, Leader chat stays available to answer questions from the saved Mission history and merge results. The Mission stays Done.

If the Leader cannot establish that a repair preserves the reviewed behavior and shared contracts, it runs combined Verify. That review includes the recorded merge results for Projects already merged and the repaired commits for remaining Projects.

The Host records merge intent before changing Git. If it stops before recording the outcome, it checks Git on restart, records a proven success once, and pauses any uncertain outcome for inspection. The user reviews the recovered state and approves before the Host starts any remaining merge.

The planned restart workflow preserves worktrees and interrupted attempts for recovery, including an unfinished Adversarial Review through **Resume All**.

See the [scope decision](../adr/0006-global-plan-and-project-missions.md), [Code Mode and sandbox helper decision](../adr/0008-code-mode-and-sandbox-helper.md), and [specification storage](data.md).
