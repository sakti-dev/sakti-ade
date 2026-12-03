# Design System — Sakti Code

## Visual Direction

- **Mode**: Operate (desktop coding agent, dark-first).
- **Craft Bar**: Cursor and Linear—razor-sharp `1px` hierarchy, zero decorative clutter, keyboard-first ergonomics.

## Color Palette

- **Base Canvas (`--bg-app`)**: `#141416`
- **Left Sidebar & Header (`--bg-sidebar`)**: `#1b1b1e`
- **Right Inspector (`--bg-panel`)**: `#18181b`
- **Elevated / Active Surface (`--bg-elevated`)**: `#222226`
- **Hover Surface (`--bg-hover`)**: `#2a2a2f`
- **Hairline Border (`--border`)**: `#27272c`
- **Strong Border (`--border-strong`)**: `#34343b`
- **Primary Ink (`--text-primary`)**: `#ececef`
- **Secondary Ink (`--text-secondary`)**: `#a1a1aa`
- **Muted Ink (`--text-muted`)**: `#9ca3af`
- **Focus / Primary Accent (`--accent`)**: `#2563eb` (`rgba(37, 99, 235, 0.16)` soft)
- **Semantic Status**:
  - Working / Ready to merge: `#22c55e` (emerald `#10b981` for Observations)
  - Ready to review / Tool: `#f59e0b`
  - Error / Deletion: `#ef4444`

## Typography

- **UI Sans**: System stack (`-apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif`), `13px–13.5px` base, `1.5–1.65` line-height.
- **Code & Tabular Data**: Monospace (`ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace`), `11px–12px`, `font-variant-numeric: tabular-nums` for token counts, timings, and line numbers.

## Layout & Navigation

- **Unified Top Header (`40px`)**:
  - Left (`232px`): App mark + `panel-left-close` / `panel-left-open` toggle.
  - Center (`1fr`): Chrome-style top-rounded tabs with inverted bottom-corner curves. First tab is always **Chat** (pinned, non-closable); additional worktree-scoped tabs (files, preview, terminal) open to its right.
  - Right (`276px`): `panel-right-close` / `panel-right-open` toggle + Settings.
- **Left Sidebar (`232px`, collapsible)**:
  - Search input.
  - Pinned **Plan (`main`)** entry.
  - **Missions** list (worktree-based tasks with 2-line goal summary, status icon, and right-side hover popover) + Kanban board toggle (`⊞`).
  - Pinned **Archived** accordion above the bottom dock.
  - Centered horizontal **Projects** dock (Zen Browser-style workspace pills).
- **Right Inspector (`276px`, collapsible)**:
  - **Files** tab (`Names` / `Contents` + file tree).
  - **Context** tab with **Standard Memory** vs. **Observational Memory** switcher (`MESSAGES` + `OBSERVATIONS` bars, `System` vs. `History` payload accordions).
