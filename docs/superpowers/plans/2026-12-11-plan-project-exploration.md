# Project registration and scoped Plan exploration

**Status.** Packaged for Dot as `plan-project-exploration`. Builds on `2a1803e`. The handoff spec fixes the wire details and read budgets.

**Goal.** Register two existing local Git repositories, ask a question that spans both from global Plan, and get an answer grounded in files from the selected Projects. Keep the same conversation usable with zero Projects.

## Proposed product behavior

1. From Plan, choose **Add Project** to open the operating system's folder picker. Select an existing local Git checkout and confirm. Cancel leaves the registry unchanged. The Client passes the selected absolute path to the local Host for validation. Project records survive a Host restart. Registering the same repository again returns the existing record. Different clones can be registered independently, including clones that share a remote URL.
2. Select one or more registered Projects for the next message. Show the selected Projects before sending and retain the scope on that turn in the transcript. An empty selection is ordinary Plan chat. Keep one global transcript when the Project selection changes. Automatic Project suggestions and asking to expand scope can build on the same selection later.
3. For a scoped turn, read tracked text from the selected repositories at their committed `HEAD` when the Host prepares the turn. Show the resolved commit for each Project used in the answer. The default scope of this first slice is committed source. Reading working-tree edits can be decided separately.
4. Return an answer that identifies which files support its conclusions. If a selected checkout is unavailable, show which Project stopped the turn and let the user change scope or retry. Plan can later carry the findings into one Mission across both repos. Approval and **Specify** are the next slice. [Product model](../../architecture/product-model.md) · [Global Plan and Mission scope](../../adr/0006-global-plan-and-project-missions.md)

## Draft contract and execution

- Add `GET /v1/projects` for the registry and `POST /v1/projects` for registration by absolute checkout path. Use a Host-issued stable `project_id`. Identify aliases and linked worktrees by the canonical Git common directory and give independent clones different IDs. A Project retains the canonical checkout used for reads. Registrations must not clone, fetch, switch branches, install hooks, or run repository code.
- Extend `POST /v1/plan/turns` with optional `project_ids`. Missing or empty keeps the current zero-Project behavior. Treat scope as a set, canonicalize it before comparing replayed submissions, and reject unknown IDs before accepting a new turn. Preserve duplicate-request handling before checking whether another turn is active. Persist selected IDs and resolved commit provenance alongside the turn. Store old turns as unscoped when upgrading the current SQLite database.
- Keep the current Vibe process profile and its empty working directory. The Host supplies bounded repository context. Start with tracked path listings. Let Plan request a bounded list of repository-relative text paths from those listings, then let the Host read the corresponding blobs by exact object ID at the recorded commit. A path request includes `project_id` and a tracked path. Validate every path against the turn's scoped tree, skip symlinks, submodule entries, binary blobs, and oversized files, and surface unsupported paths without broadening access. Avoid streaming the internal path-selection reply into the user-facing answer. Use a per-Project search and byte budget so two repositories can both contribute evidence.
- Show all durable history in the Client. For model context on a later turn, include completed earlier exchanges only when their Project scope is a subset of the current selection. Unscoped messages remain eligible. This preserves follow-up context without carrying an earlier Project's repository excerpts into a narrower turn.

## Work packages for the handoff

| Area | Files and changes |
| --- | --- |
| Shared contract | Add `crates/protocol/src/project.rs` and `crates/protocol/tests/project_wire.rs`. Extend `crates/protocol/src/plan.rs`, its wire tests, and exports in `crates/protocol/src/lib.rs`. Document status codes, errors, limits, old-client behavior, and replay identity in `docs/architecture/protocol.md`. |
| Registration and storage | Add `apps/host/src/projects/mod.rs` and `apps/host/src/projects/git.rs`. Wire project routes through `apps/host/src/http.rs` and the existing Host state. Extend `apps/host/src/plan/store.rs` for additive schema migration and durable turn scope. Document identity and storage in `docs/architecture/data.md`. |
| Scoped exploration | Add `apps/host/src/plan/explore.rs`. Keep Git selection and blob loading on the Host and route only bounded evidence through `apps/host/src/plan/vibe.rs`. Keep the existing unscoped execution path. |
| Client | Extend `apps/client/src/PlanScreen.tsx`, `apps/client/src/plan-api.ts`, `apps/client/nsh.json`, and `apps/client/App.test.tsx`. Open a native directory chooser from **Add Project** and submit the selected folder only after confirmation. Show a validation error if the Host rejects the folder, with the option to choose another. Add the scope selector and display Projects and revisions alongside the answer. Update `DESIGN.md` with these interaction states. |
| Local verification | Extend `scripts/smoke-plan.sh` and `apps/host/tests/fixtures/fake-vibe-acp.sh` with local Git fixtures and scope assertions. Run the workspace checks from `AGENTS.md`, both Host smoke tests, and `nsh check apps/client` and `nsh test apps/client`. Verify the flow in the native Linux Client. |

## Acceptance before commit

1. Select `api` and `desktop` through the native folder picker. Confirm cancellation creates no Project and selecting a non-Git folder shows a validation error. Repeat registration through a path alias and confirm the Project ID stays stable. Restart the Host and confirm both Projects are available in the same global Plan.
2. Ask which response field connects the API route to the desktop view. The reply identifies one tracked file in each repository and shows their source commits. A third registered repository contributes no files when it is outside the selection.
3. Narrow a follow-up to `api` and verify earlier `desktop` evidence is omitted from the model request. The earlier answer remains visible in the transcript. An unscoped turn still behaves as before.
4. Verify existing stores migrate, duplicate IDs cannot change scope, repo ref changes cannot swap the pinned files, and path or file-type checks reject reads outside the selected tree. Check that the working trees and branch tips are unchanged.

## Implementation decisions

- Use the native Linux folder picker. If the pinned NSH 0.9.0 TSX API lacks a directory chooser, bridge to GTK's asynchronous folder picker through a narrow Client extension. The local Client and Host share a filesystem. A remote Host will need its own directory selection flow.
- Read committed `HEAD` and use explicit per-turn Project selection in this slice. This gives each answer a stable source revision and lets the user see which repos will contribute evidence before sending.
