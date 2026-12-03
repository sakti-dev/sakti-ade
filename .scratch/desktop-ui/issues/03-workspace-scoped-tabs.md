# 03: Workspace-Scoped Center Tabs & Pinned Chat Tab

**What to build:** The 40px top header containing Chrome-style **Tabs** scoped to the active **Workspace** (**Plan** or **Mission**), with **Chat** always pinned and non-closable as the first **Tab**, and switching **Workspaces** restoring that workspace's open **Tabs**.

**Blocked by:** 02: Workspace Sidebar (Plan, Missions & Archived)

**Status:** done

- [x] Renders the 40px top header with Chrome-style **Tabs**
- [x] **Chat** is always the first, pinned, non-closable **Tab** in every **Workspace**
- [x] Extra **Tabs** can be activated and closed, and are scoped per active **Workspace**
- [x] Switching **Workspaces** preserves and restores each workspace's own **Tabs**
- [x] Covered by colocated `__tests__/` tests
