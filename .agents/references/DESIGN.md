# Design

Sakti is dark-first and keyboard-driven on desktop. Use hairline borders and a restrained palette. Keep labels that orient the user or help them act, and pair color with text or an icon for status.

A compatible local Host opens the workspace. The connection screen keeps **Check again** when it cannot connect. **Captain** uses one transcript with a persistent composer, a fixed connection area, and explicit per-message Project selection. The Captain domain owns the draft and conversation lifecycle. In the Linux Client, Tab reaches the composer and Send, and Enter in the composer sends. The Client uses the Sakti light and dark theme tokens with the system appearance.

## Desktop

- Use a compact header and a left rail for Inbox, Files, Git, Context, Scripts and Settings. Inbox pins global **Captain** above Mission search and keeps **Archived** at the bottom when archive data is available.
- Put registered Projects in a scrollable strip at the top right, just before the terminal toggle. Use 28 px tabs, a 3 px inset, a warm top-edge glow for the active Project, and a divider before the plus. The plus opens a full-width Add Project page with two entry actions and Recent Projects below them. Captain’s composer owns its per-message Project scope. A multi-repository Mission opens one conversation. Mission chat, Work Slices, files and diffs use the main pane’s tabs.
- Context replaces the main pane with the active conversation’s available instructions and history. The terminal opens below the main pane. Keep a thin status bar for connection and session status.
- Settings uses the same header height and returns to the mounted Workspace. During reconnect, retain the last available content and update status in place. [Desktop implementation plan](../../docs/plans/nsh-desktop-workspace.md)

## Android

Open global Plan or a Mission from the Project and Mission list. Give chat, progress, and review their own screens. Keep the selected Mission and repository clear when opening a diff, and return the user to the same place in the conversation afterward. Use platform navigation, touch targets, and text scaling.

## Visual tokens

| Role | Value |
| --- | --- |
| Base canvas | `#000000` |
| Sidebar and header | `#080808` |
| Rail | `#0d0d0d` |
| Elevated surface | `#191919` |
| Hover surface | `#2a2a2a` |
| Hairline border | `#24211e` |
| Strong border | `#484848` |
| Primary text | `#eeeeee` |
| Secondary and muted text | `#b4b4b4` |
| Focus and primary accent | `#ffe0c2` |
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
| Connection drops or recovers | Replace the indicator and label in the fixed status bar without moving the transcript | Same |
| Empty history becomes a transcript | The first accepted row replaces empty guidance; no decorative motion on recycled rows | Same |
| Project needs onboarding | Show a setup card above Captain’s composer. Keep the composer anchored when the card appears or is dismissed. | Same |
| Open or leave Project onboarding | Select the Onboarding Mission in Inbox and show its chat. Keep the Captain draft when switching back. | Same |

### Workspace and Settings motion

The Sakti mark and wordmark sit in a shared top bar. The desktop rail begins underneath it as a 44 px pill centered in a 56 px column. Its ends use a 22 px radius. Its controls use 32 px targets, 10 px corners, 4 px gaps, and an 11 px inset. Inbox, Files, Git, Context, and Scripts sit at the top. First run and Settings sit at the bottom. The current destination uses the peach fill, and unavailable destinations have a dimmed icon and disabled state.

A 23 px status bar spans the desktop workspace beneath the rail, Inbox, and main pane. The right side shows the latest observed connection state. The green dot accompanies the Local Host label when connected.

The main pane starts immediately beside Inbox and below the shared header. Use an 11 px corner radius, a 1 px outline, and 7 px gaps on its right and bottom. Center the Captain transcript and composer in a column up to 890 px wide. Use 13 px side insets through a 990 px viewport and 16 px through 1200 px, then scale the inset up to 42 px. Keep the composer 15 px above the inside bottom edge.

| Change | Motion | Reduced motion |
| --- | --- | --- |
| Rail button hover and press | 120 ms color transition with selected fill remaining visible | Immediate color change |
| Open Settings | 150 ms fade on the incoming pane | Immediate |
| Switch Project tabs | Keep the header fixed. Update the active fill and glow in place with a short background transition. | Update immediately. |
| Search Settings or select a section | Apply the filter or selection in place. Keep the header and back action fixed. | Same |
| Browse Skills, expand a source, or install | Shared buttons retain their hover and press feedback. Update results and install status in place, with stable rows during requests. | Immediate controls and status updates |
| Toggle an installed skill source | Use the shared switch in a distinct source header. Update the enabled count and confirmed switches in place. | Immediate controls and status updates |
| Local skills finish scanning or change enablement | Update the installed groups in place. Keep the shared switch thumb transition. | Immediate |
| Open or close the Default agent picker | Open the composer’s picker below the Settings trigger and focus Search models. Save the changed selection on close. | Same |
| Select a runtime | Transition the selected row's fill over 120 ms. Update its details and show status as the Host responds. | Immediate color change |
| Turn a runtime on or off | The switch moves when enablement begins. Show one progress message during setup, update installation details in place, and restore the confirmed switch position on failure. Background status polls leave the panel steady. | Immediate switch and status updates |
| Filter, reorder, or hide provider models | Keep the filter and model counts in place. Move rows between the visible and hidden lists and use the shared switch transition. | Immediate |
| Switch conversation, return from Settings, or reconnect | Keep geometry stable and update visible content or status together | Same |

### Shared chat window

Captain and Specify share the centered transcript, right-aligned user bubbles, full-width Markdown replies, and floating composer. Keep transition cards on the same insets as the reply. A proposal card opens its review details in place, and its primary action is visible in the footer. Ordinary replies have no proposal controls.

Float the single rounded composer above the bottom of the transcript. Keep the scrollbar at the pane edge for the transcript’s full height. Let messages scroll behind the composer and leave enough room at the latest end to read the final reply. Place the multiline input above a toolbar with attachment and permissions on the left, and voice and the circular Send control on the right. Enter submits and Shift+Enter inserts a line break.

| Change | Motion | Reduced motion |
| --- | --- | --- |
| Send becomes available or is pressed | 150 ms color transition, with the existing outline for keyboard focus | Immediate color change |
| Draft wraps or resets | Grow and shrink within the composer’s height limits | Same |
| Open or leave Add Project | Keep the header fixed and swap the content below it. Keep the workspace mounted. | Same |
| Expand the clone form | Reveal the fields below the two actions and focus Repository URL. | Same |
| Tool permission resolves | Update the tool row in place and remove the action card once the Host confirms the decision. Keep the activity disclosure open if the reader opened it. | Same |
| Permissions opens or closes | Position the in-window permissions panel above the shield | Same |
| Model picker opens or closes | Position the three-column in-window overlay above the composer button and focus Search models | Same |
| Filter or select a model | Update the model list or options in place without moving the composer | Same |

### Captain entry

Match the workspace preview’s 48 px Captain button with a 10 px sidebar inset, 8 px corners, an 18 px compass, and a trailing keyboard hint. Alt+1 opens Captain. The current conversation uses the warm fill and peach outline. Hover and focus retain a visible outline.

Inbox search shares the Captain button’s horizontal edges. Use a 30 px field, 6 px corners, a 14 px search icon, and an inset focus outline that appears without moving the field.

Mission groups have a chevron and a right-aligned count. Rows use a phase icon, a single-line title, and a second line for multiple Projects or an attention label. Keep 3 px between rows, and use the warm inset fill for the selected Mission. Done and Archived start collapsed. Search expands matching groups temporarily and preserves the previous collapsed state. Archived stays at the bottom of Inbox.

Hover or focus a Mission row to reveal its full title and available details in a 320 px in-window NSH overlay, with 8 px of clearance at the window edges. Open after 100 ms on hover and immediately on keyboard focus. Moving to another row replaces the open card. Allow 150 ms to cross from the row into the card. Pressing the row closes the card and opens the Mission.

| Change | Motion | Reduced motion |
| --- | --- | --- |
| Hover or return to Captain | 120 ms color transition | Immediate |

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

### Mission phase navigation

Place the active Mission title, phase, and actions in the workspace header between the Sakti brand and Project tabs. Truncate long titles to keep the header on one line. List specification files inside **Proposal approved**. Opening a file selects its own document tab with the saved contents for that revision. Chat is pinned first in the main pane's tab strip and has no close action. Show the strip only while a specification, file, diff, Explore run, or Worker attempt is open.

| Change | Motion | Reduced motion |
| --- | --- | --- |
| Open or reload a Mission | Keep the workspace header and pane fixed while the Host resolves the phase | Same |
| Review Build or return to the specification | Switch content in the same pane and retain the mounted panel state | Same |
| Build is recorded or the Host advances the phase | Update the phase label and action availability in place | Same |

### Files

With no Mission selected, Files, Git, and Scripts follow the active Project tab. With no Project open, keep the rail available and show a short empty state. Use sample content in the release preview.

The Files rail uses the same sidebar width and search treatment as Inbox. With an active Mission, the tree browses that Mission's worktree for the selected Project. A Mission with multiple Projects shows compact text tabs with an underline on the selected Project. An unavailable worktree shows its state in place of the tree. Click a file once or press Enter on it to open its tab. Arrow keys move selection within the tree. File tabs attach to the main pane with a static warm highlight on the active tab. The read-only viewer keeps the Project and path above the source and separates line numbers from selectable text.

| Change | Motion | Reduced motion |
| --- | --- | --- |
| Switch Inbox and Files | Swap the visible sidebar and main content in place and keep both views mounted | Same |
| Expand a folder or filter the tree | Update rows in place and preserve the folder expansion when search is cleared | Same |
| Open, select, or close a file tab | Keep the strip fixed and update the selected fill and top-edge highlight | Same |

Middle-click closes a closable workspace tab using the same action as its close button. Pinned chat tabs keep their position.

### Git

Keep the Files sidebar width and search alignment. For an active Mission, list changes across its Projects below **View all changes**, grouped under **Integrated** and **In progress**. Use one row per Project and path. If several Workers touched a file, show the Worker count on that row and label each diff with its Worker and Git stage in the main pane. A file with both integrated and pending edits appears under **In progress** with both versions in the diff pane. File and aggregate diffs use the shared tab strip and render unified diffs with hunk ranges, line numbers, and added and removed lines.

| Change | Motion | Reduced motion |
| --- | --- | --- |
| Filter or expand a change group | Update the rows in place and keep the search field and group headers stable | Same |
| Open a diff or return to a source tab | Reuse the tab strip and preserve the previous tab’s content | Same |

### Context

Place a context indicator beside the composer’s model picker. Its hover card shows the latest reported token usage and opens the full breakdown with **View details**. Keep the Mission composer visible in In Review and Done. Review messages can request changes within the Mission, while Done chat discusses saved work in place. Context remains in the composer toolbar throughout. For conversations without a composer, anchor the same indicator at the bottom-right. The breakdown lists the active session’s model, reported usage, instructions, and references. Keep History in chronological order and reveal each message or tool payload in place. Identify missing captures and label usage with the scope reported by the runtime.

| Change | Motion | Reduced motion |
| --- | --- | --- |
| Open context usage | Reveal the card above the indicator and keep the composer in place | Immediate |
| Open context details or return to chat | Close the hover card and switch panes while retaining the conversation and draft | Same |
| Expand an item or load more tool calls | Reveal details below the row and keep its label in place | Immediate |

### Terminal

Open the terminal below the main pane, with the rail and sidebar in place. The header toggle and Ctrl+Backtick show or hide it. A native resize handle separates it from the workspace. The Linux Client starts the user’s default shell in their home directory when they first open the panel. Keep the local session running while the panel is hidden and show a New shell action after it exits.

Settings lets the user save a terminal font family or leave the field blank for automatic selection. Show which font Auto resolves to. Apply the saved font to the open terminal in place.

| Change | Motion | Reduced motion |
| --- | --- | --- |
| Show or hide terminal | Resize the main pane in place and move focus to the terminal or its toggle | Same |
| Resize the terminal | Follow the pointer or resize shortcut within the panel bounds | Same |
| Display terminal output | Keep the native terminal’s cursor and scrollback behavior | Same |
| Save terminal font | Reflow the terminal grid in place and keep the session running | Same |

### Scripts

Group available scripts by Project in the active Mission. Show each name and command on a compact row. Keep Run, Stop, and Restart controls on the script row in the Scripts sidebar. Selecting a script focuses its terminal. Keep both split-group members visible, with indentation and a tree guide beneath the group header.

List standalone scripts and split groups on the right side as soon as the terminal panel opens, grouped by Project. Each split group occupies one entry and displays both panes when selected. Select the first available split or script on initial open. Selecting a managed terminal highlights its script or group in the sidebar. Managed entries stay pinned after exit or stop and retain the last run’s output. New terminal opens an independent shell in the selected Project’s Mission working copy. Only manual terminal entries have a Close action. Agent-started scripts update the list without changing terminal selection.

| Change | Motion | Reduced motion |
| --- | --- | --- |
| Expand or collapse a split group | Native tree reveal | Immediate |
| Open a script or split group | Focus the existing terminal or open the panel in place | Same |

## Mission chat motion inventory

| Change | Motion | Reduced motion |
| --- | --- | --- |
| Chat tabs and inline actions | Existing hover and focus states, with short background transitions | Action states update immediately |
| Transcript and composer | Keep the composer anchored while the transcript grows; reserve its measured height at the latest end | Same layout and scroll behavior |

### Worker conversations

One click in the Work Slices graph opens the current attempt in a Mission tab. Use the tab as the conversation title. Show exceptional Worker states and recovery actions in the transcript. Only enable sending when the Host confirms that attempt can accept a message.

Show the Worker’s pending model switch or runtime handoff as a muted line above the composer. Keep the composer anchored as the line appears and while the current reply streams. When the new turn dispatches, put a permanent from → to marker immediately above it. In the composer, show Stop for an active Worker with an empty draft. Typing switches the same control to Steer, which queues the message for the next Worker turn. Show Resume with the confirmed stop status in the transcript.

| Change | Motion | Reduced motion |
| --- | --- | --- |
| Open a slice or switch attempts | Update the active tab’s fill and top highlight while the pane keeps its size | Immediate |
| Expand the Leader handoff | Reveal the saved scope, acceptance criteria, dependencies, and references in place. Keep the composer anchored. | Immediate |
| Expand or refresh Work Slices | Update the graph in place and keep its status header stable | Same |
| Switch between Stop and Steer | Keep the composer action in place and transition its fill | Change the glyph and fill immediately |
| Finish Worker chat | Keep the transcript mounted and disable sends while the Host drains the queue | Same |

### Turn activity

Place the expandable activity tree below the agent heading and above the reply. Keep the final reply visible when the tree is collapsed. Show completed edit and write summaries below the reply using the mockup’s disclosure rows. Use **A** only when a result confirms that a file was added.

Put the summary chevron immediately after the elapsed time. Reveal the local completion time at the far right only while the pointer is over the summary row.

Group subagents in the parent turn’s activity disclosure. Keep their rows in launch order and update each row in place as the run progresses. Selecting a row opens its transcript in a chat tab titled for the task. Keep the parent conversation and draft mounted while switching tabs. Opening the same run again selects its existing tab, and closing the active child tab returns to the parent.

| Change | Motion | Reduced motion |
| --- | --- | --- |
| Expand a turn, tool call, or file group | Keep the activity icon or file marker on the leading edge. Rotate the trailing chevron as details open. | Immediate |
| A tool completes or the reply arrives | Update the existing row in place and keep the summary below the activity tree | Same |

### Release workspace preview

Captain’s compact Mission proposal shows the title, base branch summary, goal, and participating Projects. Keep **Create Mission** in the footer. **Open proposal** selects a document tab with the revision and Markdown. Reopen the same proposal in its existing tab and keep the conversation mounted while switching. Use the default agent for creation.

List every saved reference with its path and purpose in the Specify checkpoint and the Build approval review. The Build review lists references from the exact revision it will pin. Open each reference in its own document tab using the existing tab selection highlight. Returning to Chat restores the review in place.

Use the native Mission conversation as the default view after Build starts. The Mission phase and conversation sync automatically. Show preparation failures and interruptions in a chat card above **Orchestration**, with affected Projects, reasons, and recovery actions. Expand Technical details in place to show Git references and paths. After recovery, remove the card in place. The graph scrolls with the conversation and opens the existing Worker tabs. The preview scenario picker switches the fixture and its Mission immediately.

Use flat Project rows in the preparation card, with blocked Projects first. Put each reason under its Project name and align its status at the trailing edge. Keep the details disclosure, **Ask Leader**, and compact retry action on one row when space allows. Details open in place and the disclosure chevron updates immediately, including with reduced motion. **Ask Leader** sends the preparation errors into the conversation and keeps the composer draft in place.

### Project Onboarding

Open the selected Project's setup in the workspace pane. Replace the preflight,
conversation, and review states in place. Use the existing button transitions and
focus rings. State changes are immediate in reduced motion.
