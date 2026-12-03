# Sakti Code Desktop UI — Implementation Spec

## Problem Statement

Users need a dark-first desktop coding agent workspace that cleanly separates high-level planning from isolated task execution. Without a clear boundary between the planning agent on the default branch and isolated worktree missions—alongside workspace-scoped tabs, a focused chat experience, and a right-hand inspector—multi-task coding workflows become cluttered and error-prone.

## Solution

Build the Sakti Code desktop UI in `apps/desktop` using SolidJS v2, TailwindCSS v4, Solid Router, `solid-ui`-style compound components in `src/shared/ui/`, and the Vercel AI SDK (`@ai-sdk/solid` or a thin adapter) for chat streaming. Organize the application into five DDD domains (`project`, `workspace`, `chat`, `inspector`, `settings`) matching `GLOSSARY.md`, `DESIGN.md`, and `prototype/index.html`.

## User Stories

1. As a developer, I want to see my registered **Projects** in a centered horizontal dock at the bottom of the left sidebar, so that I can switch repositories with one click.
2. As a developer, I want each **Project** to have a single pinned **Plan** at the top of the left sidebar, so that I always know where to design changes on the default (`main`) branch.
3. As a developer, I want to talk to the **Plan** agent to design changes and spawn **Missions**, so that implementation work happens in isolated git worktrees.
4. As a developer, I want to see active **Missions** listed below **Plan** in the left sidebar, so that I can switch between concurrent tasks.
5. As a developer, I want to move completed or dismissed **Missions** to **Archived**, so that my active **Missions** list stays focused.
6. As a developer, I want the 40px top header to display Chrome-style **Tabs** scoped to the active **Workspace** (**Plan** or **Mission**), so that switching workspaces restores that workspace's exact open tabs.
7. As a developer, I want **Chat** to be the pinned, non-closable first **Tab** for every **Workspace**, so that I never lose access to the workspace's 1:1 agent conversation.
8. As a developer, I want to send messages, view streamed responses, and inspect tool calls in **Chat** powered by the Vercel AI SDK, so that agent interactions feel responsive and reliable.
9. As a developer, I want a collapsible Right **Inspector** with **Files** and **Context** views, so that I can browse workspace files and inspect memory without leaving the chat.
10. As a developer, I want clicking a file in the **Inspector**'s **Files** view to open it as a new **Tab** in the center header, so that I can read or inspect files in the main pane.
11. As a developer, I want the **Context** view in the **Inspector** to display either **Standard Memory** or **Observational Memory** based on the global **Settings** configuration, so that the inspector stays uncluttered.
12. As a developer, I want a global **Settings** view where I can configure the memory mode (**Standard Memory** vs. **Observational Memory**) and app preferences, so that my workflow is tailored to my needs.
13. As a developer, I want panel collapse/expand controls (left sidebar and right **Inspector**) with crisp Lucide icons, so that I can maximize screen space when needed.

## Implementation Decisions

- **DDD Domain Structure**:
  - `project`: Project registry and bottom-dock switcher.
  - `workspace`: **Plan**, **Missions**, **Archived**, and **Workspace**-scoped **Tabs** (with **Chat** pinned first).
  - `chat`: 1:1 **Chat** conversation per **Workspace**, backed by Vercel AI SDK (`@ai-sdk/solid` or a thin adapter for `solid-js@2.0.4`).
  - `inspector`: Right-hand **Inspector** with **Files** (opens **Tabs** on click) and **Context** (renders **Standard Memory** or **Observational Memory** based on global **Settings**).
  - `settings`: Global app settings, including the Memory Mode toggle (**Standard Memory** vs. **Observational Memory**).
- **UI Component Pattern**:
  - Adopt `solid-ui` (`/tmp/solid-ui`) compound component patterns in `src/shared/ui/` (e.g., `Tabs`, `Button`, `Tooltip`, `ScrollArea`, `Badge`) so domain components remain declarative and maintainable.
- **Design System**:
  - Follow `DESIGN.md` and `prototype/index.html` tokens (`#141416` / `#1b1b1e` / `#18181b` surfaces, `#27272c` hairline borders, dark-first).
- **Routing**:
  - Use `@solidjs/router` with `hashHistory()` so routes work identically in dev and packaged Electron `file://` builds.

## Testing Decisions

- **Primary Seam**: Render `<App />` with `@solidjs/testing-library` against a single mocked transport/service boundary (in-memory **Workspace** + **Chat** transport).
- **What Makes a Good Test**: Test external user-visible behavior only—switching **Projects**, selecting **Plan** vs. **Mission**, opening/closing **Workspace**-scoped **Tabs**, sending a **Chat** message, and toggling **Inspector** (**Files** / **Context**) and **Settings**—without asserting on internal Solid signals or private helpers.
- **Colocation**: Place all tests in `__tests__/` directories right next to the code they test.

## Out of Scope

- Backend/server implementation, real git worktree creation, or LLM provider credentials (mocked/stubbed at the transport seam for UI buildout).
- Multi-window management or auto-updater wiring.

## Further Notes

- Reference `GLOSSARY.md` for canonical terminology, `DESIGN.md` and `prototype/index.html` for visual craft, and `/tmp/solid-ui` for compound component structure.
- Next step: run `/to-tickets` to break this spec into tracer-bullet tickets with blocking edges.
