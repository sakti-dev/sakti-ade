# Product model

This is the planned workflow after the Client–Host scaffold.

## Plan and approval

Plan is global and available before the first Project exists. It can register a repository or help the user clone or initialize one when the source and destination are clear. It selects relevant registered Projects for scoped, read-only exploration, names what it selected, and asks when the choice materially changes the scope. The user can restrict the scope.

A proposal names the participating Projects and their base branches. One **Approve Mission** action approves the entire proposed scope. Adding a Project after approval requires the user to approve the expanded scope. One Mission can span several Projects when they share a specification and acceptance check. Independently deliverable proposals can belong to one Shared Goal, with separate approvals and progress links in Plan.

Plan hands the brief, findings, and constraints to the Mission. The Leader and user settle the technical approach in **Specify**. Decisions that change a Shared Goal across several Missions return to Plan.

## Execution

A Mission has one conversation, Leader, specification, lifecycle, and dependency graph. Each participating repository has its own Mission worktree, diff, and merge outcome. Every Work Slice that writes code targets one Project. The scheduler runs eligible slices as their dependencies complete and capacity is available.

For a change shared by an API and a desktop app, the Leader defines the common contract during Specify. API and desktop implementation slices can then run in parallel. A shared acceptance check depends on both and tests their integration. The Project dock shows the same Mission under API and Desktop. Selecting a different repository in the Mission changes the diff and files in view.

## Review and merge

In Verify, a fresh read-only Adversarial Review checks the combined changes against the approved specification. Findings return to Build. A passing result opens **In Review**, where the user can request changes or approve merge.

One **Merge** action starts the displayed sequence. Sakti checks repository readiness before merging, records each outcome, and stops at the first failure. If API merges and desktop conflicts, the API merge remains recorded and the Mission stays **In Review**. The Leader repairs the affected worktree through Conflict Recovery. A behavior-preserving repair runs the relevant checks before the user retries the failed repository. Changes to behavior or a shared contract return the Mission to combined Adversarial Review. **Done** requires all required merges and satisfaction of the shared acceptance criteria.

The planned restart workflow preserves worktrees and interrupted attempts for recovery, including an unfinished Adversarial Review through **Resume All**.

See the [scope decision](../adr/0006-global-plan-and-project-missions.md) and [specification storage](data.md).
