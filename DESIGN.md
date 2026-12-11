# Design

Sakti is dark-first and keyboard-driven on desktop. Use hairline borders and a restrained palette. Keep labels that orient the user or help them act, and pair color with text or an icon for status.

The scaffold presents a native connection status and **Check again** action. The workspaces below describe the planned product UI.

## Desktop

- Use a 40 px header across the whole window. Put the sidebar toggle on the left, workspace tabs in the center, and Inspector and Settings controls on the right. **Chat** is the first tab, always pinned. Files, diffs, and other open tabs belong to the selected workspace.
- In the collapsible left sidebar, pin global **Plan** above the Mission list. Place **Archived** above the centered **Projects** dock. The dock filters the Mission list and restores the last workspace and tabs for the selected Project.
- Show a multi-repository Mission in each participating Project. A row like **Rilis SSO** with **API · Desktop** opens the same Mission and conversation from either Project. Choose the repository within the Mission to change the file and diff views.
- In the collapsible right **Inspector**, give **Files** and **Context** separate views. Files follows the selected repository. Context follows the active Plan or Mission and can show Standard Memory or Observational Memory.

## Android

Open global Plan or a Mission from the Project and Mission list. Give chat, progress, and review their own screens. Keep the selected Mission and repository clear when opening a diff, and return the user to the same place in the conversation afterward. Use platform navigation, touch targets, and text scaling.

## Visual tokens

| Role | Value |
| --- | --- |
| Base canvas | `#141416` |
| Sidebar and header | `#1b1b1e` |
| Inspector | `#18181b` |
| Elevated or active surface | `#222226` |
| Hover surface | `#2a2a2f` |
| Hairline border | `#27272c` |
| Strong border | `#34343b` |
| Primary text | `#ececef` |
| Secondary text | `#a1a1aa` |
| Muted text | `#9ca3af` |
| Focus and primary accent | `#2563eb` at full strength, 16% for soft fills |
| Working and ready to merge | `#22c55e` |
| Observations | `#10b981` |
| Ready to review and tool activity | `#f59e0b` |
| Error and deletion | `#ef4444` |

Use system sans for interface text and system monospace for code. The desktop reference uses 13–13.5 px for UI text and 11–12 px for code and tabular data. Scale typography for platform accessibility settings.

The Electron design and full desktop prototype are available through the archive paths `old:DESIGN.md` and `old:prototype/index.html`.
