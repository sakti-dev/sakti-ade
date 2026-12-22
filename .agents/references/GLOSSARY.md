# Glossary

Terms for the planned Sakti workflow. See the [product model](../../docs/architecture/product-model.md) for how the terms fit together.

## Planning and delivery

### Project

A registered Git repository on a specific machine.

### Captain

The global planning conversation and agent. **Captain** helps the user scope outcomes, explore **Projects**, and propose **Missions**.
_Avoid_: Plan

### Project Onboarding

A **Mission** flow that researches a registered **Project** in an isolated worktree, updates its repository setup and workflow configuration with user confirmation, and merges those changes locally on completion.

### Shared Goal

One user outcome that relates several **Mission** proposals or **Missions** that can be delivered independently.

### Mission

An approved unit of work across one or more **Projects**, with one **Leader**, conversation, specification, lifecycle, and dependency graph.

### Mission Proposal

A draft prepared by **Captain** describing a proposed outcome, participating **Projects**, constraints, and acceptance criteria. User approval creates a **Mission**. A proposal may reference **Exploration** findings.

### Exploration

A read-only investigation of selected **Projects**, with findings that **Captain** or a **Mission Proposal** can reference. Exploration is optional when proposing a Mission.

### Leader

The agent responsible for the technical direction of a **Mission**. The **Leader** develops the specification with the user, defines **Work Slices** and their dependencies, and decides how to address review findings.

### Work Slice

A piece of work within a **Mission** that can depend on other **Work Slices**. A slice that writes changes targets one **Project**.

### Worker

The agent session that carries out one **Work Slice**, such as fixing a bug and testing the fix.

### Specify

The **Mission** phase where the user and **Leader** agree on the technical approach and acceptance criteria.

### Build

The **Mission** phase where the **Leader** and **Workers** implement the approved specification.

### Verify

The **Mission** phase where **Adversarial Review** checks the combined result of **Build**. A pass moves the Mission to **In Review**, and findings return it to **Build**.

### Adversarial Review

An independent, read-only review in **Verify** of one exact **Mission** result across all participating **Projects**. Each new result gets a fresh review. An interrupted review can resume against the same result.

### In Review

The human review stage where the user inspects the **Mission** result, requests changes, or approves merge.

### Done

The **Mission** state reached after all required **Project** merges are confirmed and the shared acceptance criteria are satisfied.

### Conflict Recovery

The **Leader**'s repair of a failed repository merge and the validation required before the user retries it.

## Runtime

### Client

The Sakti app you open to talk to agents, follow **Missions**, and approve actions. It connects to a **Host**.

### Host

The background part of Sakti that keeps conversations, **Missions**, and their progress, and coordinates the work. Closing the **Client** leaves the Host running.

### Scheduler

The part of the **Host** that decides which **Work Slice** can start next. It follows the dependencies set by the **Leader** and starts eligible slices as room for more **Workers** becomes available.

### Resume All

The user's workspace-wide authorization to continue eligible agent work interrupted by an accidental stop or recoverable runtime failure.

### Permission Mode

The **Mission** setting that controls when a **Worker** asks for approval during **Build**. The choices are Ask for approval, Accept edits, and Full access.

### Code Mode

Sakti's single **Host**-owned scripted tool surface through which an agent invokes **Tool Bindings** and **Transition Gates** inside a sandboxed session.

### Tool Binding

A role-scoped capability exposed inside **Code Mode** (such as reading, searching, editing, or running commands) whose scope and **Permission Mode** are enforced by the **Host**.

### Transition Gate

A precondition-checked **Tool Binding** inside **Code Mode** that validates required state before advancing or staging a workflow step.

### Runner

A process on a machine that accepts execution work from a **Host** and reports its progress and results. A **Runner** can run **Harnesses** for **Worker** sessions.

### Harness

An external coding-agent runtime that executes agent turns through ACP or a native protocol such as Pi RPC or Codex app-server.
