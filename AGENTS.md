# Sakti Code — Agent Instructions

## Project Overview
Sakti Code is a desktop coding agent built from scratch with **Electron** and **SolidJS v2**, replacing the earlier `/home/eekrain/CODE/sakti-code` implementation.

## Authoritative References
- **Product Truth**: [PRODUCT.md](PRODUCT.md)
- **Design System**: [DESIGN.md](DESIGN.md)
- **Approved UI Prototype**: [prototype/index.html](prototype/index.html)
- **Session Handoff & Next Steps**: [.agents/references/HANDOFF.md](.agents/references/HANDOFF.md)

## Core Architecture Rules
- **Stack**: Electron + SolidJS v2 (latest 2.x).
- **UI Craft Bar**: Cursor and Linear—dark-first (`#141416` / `#1b1b1e` / `#18181b`), hairline `#27272c` borders, zero decorative clutter.
- **Navigation Model**:
  - **Projects** sit in a centered horizontal dock at the bottom of the left sidebar (Zen Browser style).
  - **Plan (`main`)** is pinned at the top of the left sidebar; **Missions** (git worktrees) sit below it, with **Archived** pinned above the project dock.
  - **Center Tab Bar** lives in the `40px` top header with Chrome-style tabs; **Chat** is always the pinned, non-closable first tab, and extra tabs are scoped per active context (Plan or Mission worktree).
  - **Right Inspector** has **Files** and **Context** (supporting both **Standard Memory** and **Observational Memory**).
