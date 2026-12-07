# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Stack

Electron + SolidJS v2 + Effect v4 (in-process HTTP/WS server) + SQLite (`better-sqlite3` + Drizzle) + ACP harnesses (Mistral Vibe first)

## Users

Software developers working in a desktop coding agent environment.

## Product Purpose

A desktop coding agent built from scratch to replace the previous `sakti-code` implementation, prioritizing an uncluttered, focused interface over the previous crowded layout.

## Operating Context

- Desktop application (Electron) for coding with an AI agent.
- Successor to `/home/eekrain/CODE/sakti-code`, which suffered from UI clutter.

## Capabilities and Constraints

- Must run as an Electron desktop app using SolidJS v2.
- **Multi-harness ACP runtime**: Communicate with external coding agent harnesses (starting with Mistral Vibe) over ACP, running multiple Missions in parallel.
- **ADE-owned persistence**: Store canonical chat history, Mission state, and pending permissions in local SQLite (`userData`), keeping user repos free of runtime state (`.agents/` is reserved for declarative skills, commands, rules, and scripts).
- **Non-blocking parallel UX**: Surface cross-workspace permission requests and force-close **Resume All** recovery in a non-blocking top-right queue.

## Product Principles

- **Uncluttered by default**: Eliminate visual noise, redundant chrome, and crowded panels.
- **Clarity of focus**: Keep the developer's primary task front and center.

## Brand Commitments

- **Craft bar**: Must sit alongside **Cursor** and **Linear**—dark-first, keyboard-driven, razor-sharp hierarchy, zero decorative clutter.
