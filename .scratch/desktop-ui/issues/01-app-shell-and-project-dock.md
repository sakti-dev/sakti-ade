# 01: App Shell, Design Tokens & Project Dock

**What to build:** The dark-first 3-pane desktop shell following `DESIGN.md` and `prototype/index.html` tokens, with collapsible left sidebar and right **Inspector** (using Lucide panel toggle icons), `solid-ui`-style compound primitives in `src/shared/ui/`, and the centered horizontal **Project** dock at the bottom of the left sidebar so users can switch between **Projects**.

**Blocked by:** None (can start immediately)

**Status:** ready-for-agent

- [ ] Renders the 3-pane dark-first layout (`#141416` / `#1b1b1e` / `#18181b` surfaces, `#27272c` hairline borders)
- [ ] Left sidebar and right **Inspector** can be collapsed and expanded via panel toggle buttons
- [ ] Bottom **Project** dock displays registered **Projects** and clicking one switches the active **Project**
- [ ] Covered by colocated `__tests__/` tests at the `<App />` seam
