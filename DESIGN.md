# Design

Sakti is dark-first and keyboard-driven on desktop. Use hairline borders and a restrained palette. Keep labels that orient the user or help them act, and pair color with text or an icon for status.

A compatible local Host opens **Plan** directly. The connection screen keeps **Check again** when it cannot connect. Plan uses one transcript with a persistent composer and a fixed connection/status area; it supports explicit per-message Project selection. The screen owns the draft and connection lifecycle. In the Linux Client, Tab reaches the composer and Send, and Enter in the composer sends. Plan uses NSH's system theme roles for both appearances; the wider product workspaces below remain planned.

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


## Plan motion inventory

| Change | Motion | Reduced motion |
| --- | --- | --- |
| Open Plan after the health probe | Native fade in and rise, 240 ms | Show immediately |
| Send and Check again hover/press | Token color wash and press scale (0.97), 180 ms ease-out | Color change only, immediately |
| Reply begins, grows, completes or fails | Keep the composer fixed; update transcript text in place without animating chunks | Same |
| Connection drops or recovers | Replace status text in a fixed header; no jump or transcript transition | Same |
| Empty history becomes a transcript | The first accepted row replaces empty guidance; no decorative motion on recycled rows | Same |

### Project selection in Plan

**Add Project** opens a native Linux folder chooser. Only confirmation registers a folder. Cancel is silent; invalid directories leave the registry and current selection unchanged, with a nearby explanation. Adding a Project never selects it implicitly.

Before Send, the composer names its selected Projects or says **No Projects selected** (ordinary chat). **Choose Projects** opens a scrollable checklist with canonical checkout paths so identical names can be distinguished. At eight selected Projects, only deselection is offered. Selection is local to this composer, not a transcript filter. Each scoped turn keeps the names and full commit IDs provided by the Host. If a checkout fails, the turn names it and asks the reader to restore it or change scope.

| Change | Motion | Reduced motion |
| --- | --- | --- |
| Open or cancel folder selection | Native GTK dialog; no simultaneous custom overlay or page transition | System behavior |
| Check/uncheck a Project | Update the checkbox and scope summary together; leave transcript and keyboard focus in place | Same |
| Register, reject, or resolve commits | Inline label changes; no celebration, spinner loop or animated transcript reordering | Same |

## Plan service navigation

The Plan header opens **Agents** settings. Returning to Plan preserves its mounted
composer draft and Project selection. Agents settings starts with detected runtimes
and defaults; advanced settings and saved profiles are optional. Unsupported
runtimes must be identified rather than presented as executable choices.

Completed turns can show Mission proposal cards. Each names all participating
Projects, reviewed branch/commit snapshots and the displayed Leader selection.
**Approve Mission** opens one Specify conversation; a failed Leader start remains
visible there with retry. Back returns to the same Plan transcript.

| Change | Motion | Reduced motion |
| --- | --- | --- |
| Open Agents or Mission, return to Plan | Replace the active view; preserve the Plan subtree and draft | Same |
| Proposal status or Leader result changes | Update text in place, no chunk animation | Same |
| Approval/retry pending | Disable repeat action with a visible pending label | Same |
