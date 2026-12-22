# Sakti desktop workspace in NSH

The [Shared Chat Window implementation plan](shared-chat-window.md) specifies the chat component inventory, visual references, integration order, and acceptance checks.

## Scope

Port the approved workspace and settings previews to NSH TSX in `apps/client`. Start with the native Linux Client and the local Host. **Captain** is the UI name for global Plan and uses the existing Plan contract. The latest references are `.dot/mission-workspace-left-rail.html` and `.dot/settings.html`. The decisions below should travel with any implementation brief because those previews live outside Git.

Update the desktop section and tokens in [DESIGN.md](../../.agents/references/DESIGN.md) as part of the shell change. It currently describes a right Inspector, a bottom Project dock, and a blue accent. Keep the folder picker as an existing NSH extension. Read the vendored [NSH skill](../../.agents/skills/nsh/SKILL.md) and [design guides](../../.agents/skills/nsh-design-guides/SKILL.md) before implementation. Build against the pinned NSH 0.9.0 and check its generated declarations before choosing props. [NSH documentation](https://nsh.dev/docs/)

## Workspace behavior

- **Window.** Use a compact header, a full-height floating icon rail, a left sidebar for the selected tool, one main pane, and a thin status bar anchored at the bottom. The rail contains Inbox, Files, Git, Context, Scripts, and Settings. Give its active item a distinct fill and outline plus a focus indicator. Use near-black canvas, sidebar and dock surfaces (`#000000`, `#080808`, `#0d0d0d`) and the prototype’s warm peach `#ffe0c2` for focused or active controls. Keep neutral text and semantic diff colors. Use the same header height and divider alignment in Settings. Offer Dark, Light, and System with the fixed Sakti palette.
- **Projects.** Use a compact, contained Project tab strip at the top right next to the terminal toggle, with an add button and a horizontal overflow area. Keep its outer border close to the dock color and use a subtle static glow along the top edge of the selected tab. Selecting a Project updates repository tools. Captain stays global, the open conversation stays selected, and the composer’s explicit Project scope stays independent. A multi-Project Mission opens one Mission conversation. Where a panel needs to choose a worktree, display both the Project and worktree.
- **Inbox.** Put the outlined Captain button above Mission search. Group Missions under Todo, In Progress, In Review, and Done using the Host board projection. Keep Archived collapsible at the bottom of the sidebar. Give rows space for hover and focus, show the full Mission title and participating Projects in a preview anchored beside the row, and keep long titles from enlarging the header. Captain has a single chat surface. Missions use an attached tab strip for chat, Work Slice conversations and opened file or diff views. The first tab sits flush with the pane, tabs fill the strip’s height, and the active tab retains its right corner and subtle top glow.
- **Chat.** Use one transcript and composer shared by Captain, Mission, and Worker chat where sending is supported. Align user messages to the right. Put agent activity and the final summary below the agent header at full width. **Worked for Xs** expands to a tree of grouped actions in execution order, with the final summary visible beneath. Use **Wrote N files** and **Edited N files** accordions with **A** and **M** on their headings. Render raw tool details as expandable, selectable JSON wherever the Host supplies them. Align permission, error, and transition cards with the same content inset on both sides. Take the transition-card hierarchy from the old worktree and populate it with actual state, references, and next available actions. Show merge completion only when the Host reports it.
- **Composer.** Use one rounded multiline surface with attachment and permission controls on the lower left, and model, optional microphone, and a circular Send or Stop on the lower right. Keep Project registration and explicit Captain scope in the header. Open the model picker above the input with a provider rail, search, models, and a detail column for supported options such as reasoning effort. Keep permission selection on the shield beside Attach. The three intended choices are Ask for approval, Accept edits, and Full access. Only enable the modes the selected provider and phase support. Make attachment, file mentions, skill and command suggestions, and voice depend on their actual integrations.
- **Files and Git.** Put search at the top of both sidebars. Open files and diffs in main-pane tabs. Git puts **View all changes** below search, followed by separate collapsible Staged Changes and Changes groups with right-aligned counts. Render a file header, add/delete counts, hunk ranges, line numbers, and added/deleted rows in the diff. Git is an inspection surface with agent-managed mutations. Treat a Mission comparison against its base and a worktree’s staged or unstaged changes as separate data sources.
- **Context.** Selecting Context shows context navigation in the sidebar and replaces the main content with the available instructions, references, and **History** for the active conversation. Expand tool calls to see the available arguments and results. Switching to Inbox restores the same chat, draft and scroll position. Render the Host’s observable, redacted request snapshot with its turn ID and distinguish an unavailable section from an empty one.
- **Terminal and Scripts.** Open terminal sessions in a resizable panel below the main pane, with focus restored when toggling and the session retained when the panel is hidden. Keep commands scoped to the selected worktree when opening a session or running a script. Bind the scope to the session for its lifetime and display it. The Scripts rail lists runnable tasks and their current state. The status bar shows connection and supported usage windows with names, values and refresh state. Put terminal and session controls at the right and usage at the left.
- **Settings.** Use the same shell styling with a Back to workspace control, search beneath it, and a Providers section for detection, enablement, install or probe actions, provider-specific configuration and available models. Use installed or explicitly configured runtimes first and the managed executable as fallback. Keep one default runtime and model for the phases. At the relevant approval, show that default and allow supported phase overrides. Use actual provider options and keep Display name and accent color out of Settings.
- **First run.** Show a three-step wizard for Providers, Appearance, and Project. Providers can be enabled immediately. Use a compact connected stepper with dots and labels. Keep the dark, blurred backdrop and require explicit wizard actions to advance or dismiss. On the final step, keep Add local folder and Clone repository inside the Project card, with **Skip for now** in the footer. Use the OS directory picker; clone adds a destination field joined to its Browse button. Persist completion separately from Project count so Captain works with zero repositories and the wizard stays completed on restart.

## NSH elements

| Surface | NSH elements and composition |
| --- | --- |
| Shell, rail, headers, status | `View`, `Text`, `Image` and keyboard bindings from `nsh`. Use app `IconButton` over `Button` with `Tooltip` from `nsh/base`. Keep the shell mounted while exchanging the sidebar and main content. |
| Project and Mission tabs | Prototype `Tabs` and `Tab` for keyboard selection. Use a `Scroll` strip and styled `Button` triggers if the base tabs cannot express the attached edges or separate close controls. Preserve selected semantics and arrow navigation whichever primitive is used. |
| Inbox and repository sidebars | `Input` for search, independent `Collapsible` or `Accordion` sections, and `Tree` for files. Use a controlled `Popover` for the Mission preview with pointer and keyboard-focus parity. |
| Transcript and context | `Scroll` initially. Evaluate `List` for large histories once variable row heights, incremental streaming and scroll anchoring pass on GTK. Use `TextView` for Markdown, `Collapsible` for activity and JSON, and selectable monospace text for details. |
| Composer and picker | Multiline `Input`, with growth bounded by the viewport. Use `Popover`, search `Input`, and a `List` of choices for the compound model picker. Use `Menu` and `MenuItem` for permissions and a `Button` for Send or Stop. |
| Files and diffs | Start with read-only source display and `DiffView` placed under Sakti’s file headers. Use Host-projected hunk rows if the native element cannot render the supplied hunk ranges or large diff boundaries correctly. |
| Terminal | Use a vertical `ResizablePanelGroup` with `ResizablePanel` and native `Terminal`. Wire its data and resize callbacks to the session transport and write received output via the terminal ref. |
| Settings and setup | `Input`, `Switch`, `Select`, `Checkbox`, `Collapsible`, and `Button`. Use a controlled `Dialog` for the wizard and verify outside click and Escape behavior on GTK. Compose the compact stepper using `View` and `Text`. Use the existing native folder-picker bridge. |

[NSH element catalog](https://nsh.dev/elements/) · [Base components](https://nsh.dev/modules/nsh-base/) · [Input](https://nsh.dev/elements/input/) · [Terminal](https://nsh.dev/elements/terminal/) · [Styling](https://nsh.dev/docs/styling/)

Use NSH theme tokens for shared colors, typography, radii, focus, and status. Keep the top-edge glow static. Animate panel reveals and popovers only where spatial continuity helps, with a short fade or size transition. Reduced motion makes those changes immediate. Keep streaming, live status and list reordering free of per-item animation and reserve space for the composer and status bar in all states.

## Icons

Use a small registry of locally bundled Lucide icons with a common stroke weight and token-driven color. Keep the Sakti mark for branding and Captain. Use approved provider marks for provider navigation where available, with a generic terminal glyph as fallback. Use 16 px icons for inline controls and 18–20 px in the rail. Give icon-only actions accessible names and tooltips. [Lucide icon catalog](https://lucide.dev/icons/) · [NSH design guides](https://nsh.dev/docs/design-guides/)

| Area | Icons |
| --- | --- |
| Rail | `inbox`, `folder-tree`, `git-branch`, `layers` for Context, `list-terminal` for Scripts, `settings` |
| Workspace | `panel-left`, `square-terminal`, `folder`, `plus`, `x`, `search`, `archive`, `chevron-right`, `chevron-down` |
| Chat | `paperclip`, `shield`, `star`, `mic`, `arrow-up`, `square`, `clock`, `check` |
| Repo and lifecycle | `file-text`, `file-diff`, `external-link`, `git-merge`, `circle-alert`. Keep the written **A** and **M** on activity headings. |

## Client domains and component logic

Organize the Client around product domains, following `apps/desktop/src/domains/` on branch `old`. The archived Client keeps components, stores, and nearby tests under the feature that owns them. Keep that locality in the NSH port and migrate existing files as each domain joins the workspace.

```text
apps/client/
├── nsh.json                    # Native extensions and Host capability allowlist
└── src/
    ├── App.tsx                 # App entry, Host connection and page selection
    ├── __tests__/              # Cross-domain Client tests
    ├── pages/
    │   ├── WorkspacePage.tsx   # Composes the workspace shell and its active panels
    │   └── SettingsPage.tsx    # Composes settings navigation and its active section
    ├── domains/
    │   ├── workspace/          # Header, rail, tabs, status bar, layout and navigation
    │   ├── captain/            # Global Plan turns, explicit Project scope and proposals
    │   ├── chat/               # Transcript, composer, activity and common chat behavior
    │   ├── mission/            # Mission screen and shared client contracts
    │   │   ├── inbox/          # Board loading, search, groups and hover preview
    │   │   ├── proposals/      # Proposal cards, revision and approval controls
    │   │   ├── specify/        # Specification conversation, editor and approval
    │   │   ├── build/          # Build preview, worktree preparation and retry
    │   │   └── testing/        # Mission navigation and proposal fixture
    │   ├── project/            # Registry, add/clone and native folder picker
    │   ├── repository/         # Files, Git, source and diff views for a worktree
    │   ├── context/            # Observable prompt snapshots, history and tool details
    │   ├── terminal/           # Terminal sessions, transport and panel
    │   ├── scripts/            # Script discovery and execution state
    │   ├── agents/             # Runtime, model, permissions and provider preferences
    │   ├── settings/           # Settings navigation, search and settings pages
    │   └── onboarding/         # Wizard state, progress and completion
    └── shared/
        ├── host/               # Connection and HTTP transport
        ├── lib/                # Product-neutral utilities used across domains
        └── ui/                 # Theme, icons and product-neutral NSH primitives
```

Within each domain, use `components/`, `hooks/`, `stores/` and `__tests__/` where they pull their weight. Keep a small domain flat. Keep wire types and API calls with the feature that uses them, and use named subfeatures for larger workflows such as `mission/specify/` and `mission/build/`. Tests belong near the behavior they exercise, with app-level NSH tests covering cross-domain flows.

The Mission domain root holds `MissionScreen.tsx` and the API, wire types, and review UI shared by several Mission workflows. Keep dedicated code beside its workflow, including the board transport in `inbox/` and the Specify and Build transports in their own folders. The workspace and Captain import the Mission UI they compose.

Use `pages/` for top-level destinations. A page composes domain entry points and connects navigation callbacks. The workspace domain owns Inbox, Files, Git, Context and Scripts navigation. Settings owns its section navigation. Onboarding opens as a dialog over Workspace. Keep the workspace mounted or retain its state at the app level so opening Settings and returning preserves the active conversation, draft, tabs and scroll position.

Keep the Host connection at app scope. Workspace navigation takes stable IDs and the same actions serve buttons and future keyboard shortcuts or links. Persist the last conversation selection locally, validate it against the Host on reopen, and fall back to Captain only when the Host confirms it is missing. A connection drop leaves the last successful snapshot and local UI state visible. Refresh in place on reconnect. Treat returning from Settings, recovering a connection, and reopening the Client as distinct acceptance cases. [ETA Client research](../research/eta-client-architecture.md)

- **Components compose and render.** They bind view state to NSH elements and handle small, local concerns such as whether a popover is open. Keep requests, subscriptions, retries, persistence and multi-step workflow logic in the owning domain.
- **Extract reusable or lengthy reactive behavior into a named custom hook.** Give it a small interface of reactive values and actions. Use NSH reactivity and manage cleanup with the owning lifecycle. A hook can earn its place with one caller when it makes a substantial workflow easier to read or test. Split hooks by responsibility and avoid a single hook that owns everything on a screen.
- **Use plain functions for pure rules and stores for shared state.** Grouping transcript events and projecting display rows are pure functions. State shared across surfaces has an explicit owner and lifetime. For example, workspace owns tab selection, while chat owns drafts keyed by conversation.
- **Keep cross-domain imports narrow.** Expose useful entry points and shared types at the owning domain’s boundary. The workspace composes domains through those interfaces. Use `shared/lib/` for product-neutral utilities used across domains, such as duration formatting. Keep product rules in their owning domain. Chat can accept conversation data and actions from Captain, Mission, or a Worker without importing their APIs.

For example, `ChatComposer.tsx` renders the input, controls and pending state. `useComposer` owns draft and submission behavior and calls the send action supplied by Captain, Mission or Worker chat. The domain’s API module handles the Host request. Transcript activity grouping stays in a separately testable function.

### Transcript state and “Worked for Xs”

The old Client kept one turn with start/end times, intermediate parts and a separate final summary. Its live turn showed activity as it arrived. A completed turn collapsed intermediate prose and tools under **Worked for Xs**, with the final summary visible below. Consecutive explore actions were grouped in order. The regression test covers intermediate prose and parallel tools, then checks that expanding the group reveals both tools. [Old turn view](../../../sakti-code-old/apps/desktop/src/domains/chat/components/timeline/session-turn.tsx) · [Old grouping test](../../../sakti-code-old/apps/desktop/src/domains/chat/__tests__/chat-runtime.test.ts)

- **Host data.** Preserve conversation ID, turn ID, ordered part IDs, tool call IDs and their updates, turn state, and available timing. Reconnect reconciles on those identities so repeated tool updates change one row and late results keep the original call’s position. Use Host start/end timestamps for completed duration and keep terminal errors, interruptions and permission requests visible.
- **Chat domain.** Feature adapters feed a common turn model. Derive activity groups and final summary from each turn in a pure projection shared by live and reloaded history. Prefer an explicit final-answer part when the Host supplies one. For an ordered block stream without that marker, the old Client treated prose through the last tool or thinking block as intermediate and joined the trailing text as the answer. Keep lifecycle notices visible and filter any duplicate prompt echoed as an assistant block. Group adjacent compatible actions, preserve their order and file identities, and let a different kind of event break the group. Keep nested tool arguments and results available only where the Host exposes them.
- **View state.** Keep expansion keyed by conversation, turn and stable group or part ID so row recycling and incoming updates preserve it. Show activity while a turn is running, collapse once as it completes, then honor user toggles. Keep the final answer visible. Recalculate row height and preserve the scroll anchor when expanding. A UI timer only derives the running duration from the Host start time.
- **Contract gap.** The current Captain turn wire primarily gives the Client text and status. Verify each role’s available structured parts and timing before enabling a full activity tree. Keep text-only turns readable. Test replay matching live output, repeated and out-of-order tool updates, nested expansion, and interruption with partial output.

Keep the active rail destination, conversation and repository selection as independent pieces of shell state. Key conversations by Captain, Mission ID, or Mission ID plus Work Slice ID. Key file and diff tabs by Project, worktree and path. Store drafts, scroll positions, tab selection and scroll targets against those identities while switching surfaces. Keep execution state in the Host. Keep device-local appearance, onboarding completion and layout preferences in Client persistence. Use durable Host IDs and confirmed revisions in all actions that can change a Mission.

## Host contracts and delivery order

| Pass | Work and dependency |
| --- | --- |
| 1. Native shell | Establish the theme, icons, geometry, focus and workspace identity. Mount existing Captain, Mission, and Settings entry points to keep real features reachable. Validate layout and state switching with local fixtures and on GTK. Publish the shell interfaces before independent feature work. |
| 2. Inbox and conversations | Wire the board view at `GET /v1/missions?view=board`, existing Plan turns and Mission proposal routes, and the current Specify and Build views. Wire Work Slices, Worker chat and attempt detail routes. Normalize their data for shared presentation while preserving provider and phase differences. Map event availability for activity, permission replies and transition cards before enabling actions. |
| 3A. Providers and onboarding | Reuse AgentPicker, RuntimeManager, agent preferences, installation APIs and the model capability catalog. Agree on writable provider settings, validation and restart behavior for fields without an existing contract. Wire Add local folder with the native picker. Define the Host clone operation separately, including destination collision and failure handling, before enabling Clone. |
| 3B. Repository and Context | Wire Mission diffs through `GET /v1/missions/{id}/projects/{project_id}/diff`. Define read APIs for tree, file preview, worktree status and staged/unstaged diffs where absent. Define a per-turn Context projection for references, instructions, history and redacted tool data. Use existing Mission reference and attempt data wherever it carries the required information. |
| 3C. Terminal, Scripts and status | Define the Host PTY create/attach, byte stream, input, resize, and close contract. The Host owns process lifecycle and worktree identity. Define script discovery and execution and the available provider usage windows before wiring their controls. Keep status useful with actual connection state while usage is unavailable. |
| 4. Integrate and verify | Exercise the normal workspace routes against a real local Host. Review settings, onboarding, and both appearance modes in the same native build. Extend the NSH capability allowlist only for the actual transport and routes used. |

Passes 3A–3C can progress in parallel once the shell interfaces are stable and each pass has an agreed Host contract or an explicitly marked fixture. Keep composition and shared state changes with the shell owner and feature-specific wire changes with their respective owners. Treat the existing Mission board, diff, Work Slice and Worker chat routes as the starting point. [Mission board](../../apps/host/src/missions/approval/http.rs) · [Mission diff](../../apps/host/src/missions/diffs/mod.rs) · [Worker chat](../../apps/host/src/workers/chat/http.rs)

## Release checks

- Review each new screen for domain ownership and clear rendering code. Check that reused or lengthy reactive behavior has a focused hook and that pure rules can be exercised independently of NSH rendering.
- Launch on Linux desktop against a local Host. Complete onboarding with zero Projects, reopen, send Captain a real turn, and reconnect to the completed conversation. Check directory picker confirmation and cancellation and exercise clone when available.
- Switch between Projects, Inbox and Context with an open multi-Project Mission. Verify the active chat, draft and scroll anchor survive. Open a Work Slice chat from the DAG and confirm the tab restores the correct attempt and scope. Test long Mission titles, narrow windows, Archived placement, and keyboard focus order.
- Exercise approvals and supported permission choices against the Host. Verify pending, denied, failed and retried states, streaming transcript updates, and permission cards with symmetric alignment. Make sure a failed merge stays in review.
- Compare repository tree, diff, stage counts and Context details against real Host data. For terminal support, verify resizing, toggling, reconnecting and closing the actual session. Check reduced motion and theme consistency in workspace, Settings and onboarding.
- Run `nix develop -c nsh --version`, `nix develop -c nsh check apps/client`, and `nix develop -c nsh test apps/client`. Run the native Client with `nix develop -c nsh run apps/client --target linux`. Use fixture tests for UI routing and state, and use the Host smoke and applicable Rust checks when adding Host routes.
