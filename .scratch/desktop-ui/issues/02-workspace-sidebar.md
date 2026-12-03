# 02: Workspace Sidebar (Plan, Missions & Archived)

**What to build:** The **Workspace** navigation inside the left sidebar: a single pinned **Plan** (`main` branch) at the top, active **Missions** (isolated git worktrees) below it, and **Archived** pinned above the **Project** dock, allowing users to switch the active **Workspace** and archive a **Mission**.

**Blocked by:** 01: App Shell, Design Tokens & Project Dock

**Status:** ready-for-agent

- [ ] Displays a single pinned **Plan** at the top of the left sidebar for the active **Project**
- [ ] Displays active **Missions** below **Plan** and **Archived** above the **Project** dock
- [ ] Clicking **Plan** or a **Mission** switches the active **Workspace**
- [ ] Archiving a **Mission** moves it from active **Missions** to **Archived**
- [ ] Covered by colocated `__tests__/` tests
