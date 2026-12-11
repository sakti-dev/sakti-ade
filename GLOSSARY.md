# Glossary

## Project

A top-level codebase/repository registered in Sakti Code, accessible from the bottom dock of the left sidebar.

## Plan

The single pinned routing/planning agent per **Project**, bound to the default (`main`) branch. Users talk to **Plan** to delegate requests and relevant context into **Missions**.

Proposed model: **Plan** is the global planning agent. It coordinates requests across **Projects** and is available before the first **Project** is added. See [ADR-0006](docs/adr/0006-global-plan-and-project-missions.md).

## Mission

An isolated git worktree (and its associated agent) in one **Project**, created by **Plan** to execute a specific task. Its lifecycle progresses through **Todo** (`specify`, interactive alignment with the user), **In Progress** (`build` ↔ `adversarial review` loop), **In Review** (manual human review that can return to **In Progress** or **Todo** if changes are requested), and **Done** (`done`).

Proposed model: A **Mission** is a unit of work with one **Leader**, conversation, and lifecycle. It can span multiple **Projects**, with a worktree for each participating repository.

## Shared Goal (proposed)

A user outcome coordinated by **Plan** and tracked across related **Mission** proposals and **Missions**, which can belong to different **Projects**.

## Archived

A **Mission** that has been completed or dismissed and moved out of the active **Missions** list and Kanban board.

## Adversarial Review

The agent verification loop inside **In Progress** (`build` ↔ `adversarial review`): a fresh, zero-history session that judges the **Mission**'s diff against the spec, strictly read-only. A clean pass hands the **Mission** to **In Review**; findings loop back into **Build**.

## In Review

The manual human phase after **Adversarial Review** passes: the user checks the finished work and completes the merge, requests changes (back to **In Progress**), or returns the **Mission** to **Todo**.

## Workspace

The active **Plan** or **Mission** currently selected in the left sidebar, which scopes the center **Tabs** and **Chat**.

## Chat

The pinned, non-closable first **Tab** in the center header, representing the 1:1 conversation for the active **Workspace**.

## Tab

A Chrome-style tab in the 40px top header, scoped to the active **Workspace** (e.g., **Chat**, files, diffs, or terminals).

## Inspector

The right-side panel containing **Files** and **Context**.

## Context

The **Inspector** view that displays the active **Workspace**'s memory/knowledge according to the configured memory mode.

## Standard Memory

A memory mode (configured in Settings) for explicit rules, facts, and project instructions.

## Observational Memory

A memory mode (configured in Settings) for automatically distilled session observations.

## Harness

An external coding agent runtime (such as Mistral Vibe or Antigravity) that Sakti Code communicates with over ACP to execute turns inside a **Workspace**.

## Profile

A named configuration preset (stored in SQLite and edited on `#/settings`) assigning default `(Harness, model, thinking level)` values across **Plan**, **Specify**, **Build**, and **Adversarial Review** roles.

## Leader

The **Mission**'s primary session that aligns on the spec during **Todo** (`specify`), authors the **Contract Freeze** in **Max Parallel** mode, and coordinates **Workers** (answering questions, steering, retrying, or splitting **Work Slices**) during **In Progress** (`build`).

## Worker

A short-lived, zero-history agent session spawned by the **Leader** inside its own git worktree to execute a single **Work Slice** and merge back into the **Mission** branch.

## Work Slice

One worktree-isolated unit of parallelizable work (stored as a DAG task) owned by a single **Worker**, with explicit `ownedPaths` and dependency edges.
_Avoid_: Todo (for parallel worktree units)

## Todos

An ordered list of sequential implementation steps attached to a **Work Slice** (or **Mission**) that guides a **Worker** through execution and tracks step-by-step progress (`pending`, `in_progress`, `completed`).

## Contract Freeze

The initial **Leader** turn in **Max Parallel** mode (after **Approve to Build**) that writes and commits shared interfaces, schemas, DTOs, and compilable stubs on the **Mission** branch—verified by typecheck—before **Workers** cut their worktrees.
