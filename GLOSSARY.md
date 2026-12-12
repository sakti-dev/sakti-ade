# Glossary

Terms for the planned Sakti workflow. See the [product model](docs/architecture/product-model.md) for how the terms fit together.

## Planning and delivery

### Project

A registered Git repository on a specific machine.

### Plan

The global planning conversation and agent. **Plan** helps the user scope outcomes, explore **Projects**, and propose **Missions**.

### Shared Goal

One user outcome that relates several **Mission** proposals or **Missions** that can be delivered independently.

### Mission

An approved unit of work across one or more **Projects**, with one **Leader**, conversation, specification, lifecycle, and dependency graph.

### Mission Proposal

A draft prepared by **Plan** describing a proposed outcome, participating **Projects**, constraints, and acceptance criteria. User approval creates a **Mission**. A proposal may reference **Exploration** findings.

### Exploration

A read-only investigation of selected **Projects**, with findings that **Plan** or a **Mission Proposal** can reference. Exploration is optional when proposing a Mission.

### Leader

The primary agent session for a **Mission**. The **Leader** develops the specification with the user and coordinates **Work Slices**.

### Work Slice

A dependency-tracked unit of work within a **Mission**. A **Work Slice** that writes changes targets one **Project**.

### Worker

An agent session assigned to execute one **Work Slice**.

### Specify

The **Mission** phase where the user and **Leader** agree on the technical approach and acceptance criteria.

### Build

The **Mission** phase where the **Leader** and **Workers** implement the approved specification.

### Adversarial Review

A fresh, read-only agent session in Verify that evaluates combined **Mission** changes against the specification.

### In Review

The human review stage where the user inspects the **Mission** result, requests changes, or approves merge.

### Conflict Recovery

The **Leader**'s repair of a failed repository merge and the validation required before the user retries it.

## Runtime

### Client

The native Sakti interface that connects to a **Host**.

### Host

The Sakti service that owns conversation history and **Mission** state and schedules work. It can execute work locally or assign it to a **Runner**.

### Runner

A process on a machine that accepts execution work from a **Host** and reports its progress and results. A **Runner** can run **Harnesses** for **Worker** sessions.

### Harness

An external coding-agent runtime that executes agent turns through the Agent Client Protocol.
