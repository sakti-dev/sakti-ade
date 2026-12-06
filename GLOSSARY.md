# Glossary

## Project

A top-level codebase/repository registered in Sakti Code, accessible from the bottom dock of the left sidebar.

## Plan

The single pinned routing/planning agent per **Project**, bound to the default (`main`) branch. Users talk to **Plan** to delegate requests and relevant context into **Missions**.

## Mission

An isolated git worktree (and its associated agent) created by **Plan** to execute a specific task. Its lifecycle progresses through **Todo** (`specify`, interactive alignment with the user), **In Progress** (`build` ↔ `adversarial review` loop), **In Review** (manual human review that can return to **In Progress** or **Todo** if changes are requested), and **Done** (`done`).

## Archived

A **Mission** that has been completed or dismissed and moved out of the active **Missions** list and Kanban board.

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
