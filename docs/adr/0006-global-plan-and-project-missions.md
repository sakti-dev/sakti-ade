# 0006: Global Plan and Mission scope

- **Status**: Proposed
- **Date**: 2026-12-11

Make **Plan** a global entry point that can discuss a request before any **Project** exists, help the user add their first **Project**, and coordinate changes across repositories. This gives users one place to discuss an outcome that spans repositories.

**Plan** can prepare and register a **Project** when the user's request clearly identifies the repository and destination. It asks for the details it still needs. A **Mission** starts through the existing user approval flow.

**Plan** can select relevant registered **Projects** for read-only investigation. It tells the user which **Projects** it selected and asks when the request could reasonably target different repositories. The user can limit the scope explicitly.

When an outcome is split into multiple proposals, **Plan** records their relationship under one **Shared Goal**. A card in the Plan conversation shows each proposal's scope and approval state. Each proposal can be approved separately. Once a proposal becomes a **Mission**, the same card links to it and shows its progress.

**Plan** hands each **Mission** its brief, relevant exploration findings, and shared constraints. **Specify** runs within each **Mission** after approval. The **Leader** resolves design within the **Mission**'s scope. Changes that affect several **Missions** return to **Plan** for a shared decision.

## Mission scope and sidebar

A **Mission** can span several **Projects** when a single contract and integration check govern the outcome. It has one **Leader**, conversation, and lifecycle. Each participating repository has its own worktree, diff, and merge result. Outcomes that can be delivered independently can still use separate **Missions**.

The Project dock filters the sidebar. A multi-repository **Mission** appears in each participating **Project**, and each entry opens the same **Mission**. The row lists the participating **Projects**, for example `API · Desktop`. Within the **Mission**, file and diff views identify the repository they show.

Switching **Projects** in the dock restores the destination **Project**'s last active workspace. Switching repositories within a **Mission** changes the files and diffs in view while keeping the **Mission** conversation active.

A **Mission** has one DAG. The **Leader** defines the **Work Slices**, each slice's target **Project**, and their dependencies. The scheduler launches **Workers** as their dependencies are met and capacity becomes available. Integration checks can depend on work from several repositories in the same DAG.

## Shared specification

Sakti keeps the canonical Markdown specification for a multi-repository **Mission** in its application data. When the user approves **Build**, Sakti writes the relevant shared contracts and repository-specific instructions from that revision into each **Mission** worktree under `.agents/missions/<slug>/`. A user or an external agent can read those files directly from the worktree. Changes to the canonical specification go through the **Mission**, and approved revisions refresh the worktree copies.

The generated copies are local working context by default. Documentation meant to stay with a repository can be included explicitly in its changes.

## Approval and merge

One **Approve Mission** action confirms the proposed set of **Projects** and their base branches. Adding a **Project** after approval requires the user to approve the expanded scope.

**Adversarial Review** verifies the combined changes. Once it passes, the **Mission** enters **In Review**, where the user reviews the result and completes the merges. Merge outcomes are tracked per repository. If one repository merges and another has a conflict, the **Mission** stays **In Review** and keeps the recorded successful merge. It reaches **Done** once the required merges and shared acceptance criteria are satisfied.

One **Merge** action starts the sequence shown in **In Review**. Sakti checks that the repositories are ready, attempts the merges in the displayed order, and stops at the first failure. It preserves successful merge results so the user can retry the failed repository after recovery.

Extend the existing Conflict Recovery flow to the repository that has the conflict. The **Leader** repairs its worktree, runs the relevant checks, and reports readiness for the user to retry that repository's merge. The **Mission** shows recovery progress under **In Review**. A repository that already merged retains its merge result.

A recovery that changes behavior or a shared contract returns the **Mission** to **Adversarial Review**. A repair that preserves behavior and the contract runs the relevant checks before the user retries the merge. The already-recorded merge outcomes remain available in either case.

## Existing Plan conversations

Existing per-**Project** Plan conversations remain readable from their original **Projects**. Pending proposals in those conversations remain actionable there. Users start new Plan conversations from the global entry point.
