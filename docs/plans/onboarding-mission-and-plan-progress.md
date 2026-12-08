# Comprehensive Implementation Plan: Onboarding Mission, `.agents/` Config, Multi-Select `QuestionForm`, and Silent Plan Progress Digests

> Visual reference for UI craft and progression: [onboarding-progression-mockup.html](onboarding-progression-mockup.html).
> Existing card exemplar in repo: `ApproveMissionCard` in `apps/desktop/src/domains/workspace/components/mission-actions.tsx`.

This document specifies every schema, route, prompt, UI component, edge-case guard, and verification test so isolated implementation workers (including `mistral-vibe`) can execute each step with zero guesswork.

---

## 1. Non-Negotiable Constraints

1. **No `.sakti/` directory**: All workspace config lives in `.agents/` (specifically `.agents/scripts.json` for project scripts, plus `.agents/rules/`, `.agents/skills/`, `.agents/commands/`). Clean break—do not generate or check `.sakti/` anywhere.
2. **Docked card UI, never an amber warning banner**: Onboarding entry in Plan uses a docked hairline card styled identically to `ApproveMissionCard` (`border-border bg-card flex flex-col gap-2.5 rounded-lg border px-3.5 py-3`) right above `<Composer />` in `ChatView`—never an amber/yellow strip in `App.tsx`.
3. **Scripts are required**: Onboarding is incomplete until `hasGitCommit && hasAgentsMd && hasAgentsScripts` (where `hasAgentsScripts` checks `.agents/scripts.json` specifically—not merely `.agents/` existing, since repos often already contain `.agents/skills/`).
4. **Onboarding runs as its own Mission on `project.rootPath`**:
   - `phase: "onboarding"`, `workflow: "onboarding"`, `worktreePath: null` (runs directly in `project.rootPath`, no git commit or worktree required).
   - Never enters `specify -> approve_build -> build -> review -> merge`. Completes cleanly via `transition_mission({ to: "done", summary? })`.
   - Archiving an `onboarding` Mission must **never** call `archiveMissionWorktree` on `project.rootPath`.
5. **Plan progress reports stay invisible in Plan's chat UI**:
   - Completed Missions (`completeMerge`, `markDone`, onboarding `done`) enqueue structured digests for `<projectId>:plan`.
   - Digests are injected **only** into outbound ACP `session/prompt` payloads as `<system_progress_update ...>` before `Current user message:\n...`. They are **never** written into SQLite `turns.user_text` or `turn.ack.userText`, and the UI includes a defensive strip guard if XML ever appears.

---

## 2. Workstream A — `.sakti/` -> `.agents/` Migration

### Exact File Changes
1. **`packages/server/src/scripts/scripts-config.ts`**
   - Line 90: change `path.join(dir, ".sakti", "scripts.json")` -> `path.join(dir, ".agents", "scripts.json")`.
   - Update comment/JSDoc wording from `.sakti/scripts.json` to `.agents/scripts.json`.
2. **`packages/server/src/scripts/script-runner.ts`**
   - Line 150: update error message to ``script not declared in .agents/scripts.json: ${scriptName}``.
3. **`packages/server/src/protocol.ts`**
   - Update `ScriptLaunchDto` JSDoc to reference `.agents/scripts.json`.
   - In `OnboardingStatusDto` (lines 763-768): replace `readonly hasSaktiDir: boolean;` with `readonly hasAgentsScripts: boolean;`.
4. **`packages/server/src/workspace/onboarding.ts`**
   - Replace `hasSaktiDir: pathExists(path.join(dir, ".sakti"))` with:
     ```ts
     hasAgentsScripts: pathExists(path.join(dir, ".agents", "scripts.json")),
     ```
5. **`packages/server/src/context/workspace-context.ts`**
   - In `discoverSources(root)` (lines 111-159):
     - Remove `.sakti/scripts.json`, `.sakti/rules`, `.sakti/skills`, `.sakti/commands`.
     - Add `.agents/scripts.json` (`detail: ".agents"`, `kind: "project_config"`, `label: "scripts.json"`, `path: ".agents/scripts.json"`).
     - Add `listFiles(root, ".agents/rules")` (`detail: ".agents/rules"`, `kind: "rule"`).
     - Keep `listSkillFiles(root, ".agents/skills")` and `listFiles(root, ".agents/commands")`.
6. **`packages/server/src/mission/plan-whitelist.ts` & `packages/server/src/mission/mission-prompts.ts`**
   - Remove `.sakti` references from comments, `PLAN_EDITABLE_WHITELIST_DESCRIPTION`, and `buildPlanDirective` line 49 (`.agents/**` stays editable in Plan).
   - Note: Keep `.git/**` and `node_modules/**` blocked in `plan-whitelist.ts`.
7. **`PRODUCT.md`**
   - Update line 30 `.sakti/` reference to `.agents/`.
8. **`apps/desktop/src/domains/project/stores/onboarding-store.ts`**
   - `needsOnboarding`:
     ```ts
     export const needsOnboarding = (status: OnboardingStatusDto): boolean =>
       !status.hasGitCommit || !status.hasAgentsMd || !status.hasAgentsScripts;
     ```
9. **`apps/desktop/src/domains/tabs/components/run-menu.tsx`**
   - Update comment/UI empty text from `.sakti/scripts.json` to `.agents/scripts.json`.
10. **Tests referencing `.sakti` / `hasSaktiDir` (must ALL be updated)**:
    - `packages/server/src/__tests__/workspace-context.e2e.test.ts` (assert `.agents/scripts.json`, `.agents/rules/style.md`, `.agents/skills/deploy/SKILL.md`, `.agents/commands/ship.md`)
    - `packages/server/src/__tests__/projects-scripts.e2e.test.ts` (write `.agents/scripts.json`, update `hasSaktiDir` -> `hasAgentsScripts`)
    - `packages/server/src/mission/__tests__/plan-whitelist.test.ts` (replace `.sakti/` negative assertions with non-whitelisted paths like `.git/config` and `src/index.ts`, and assert `.agents/scripts.json` IS Plan-editable)
    - `packages/server/src/__tests__/plan-mcp-missions.e2e.test.ts` (update line 931 `never .sakti/` assertion to match updated `buildPlanDirective` text)
    - `apps/desktop/src/domains/project/__tests__/onboarding-banner.test.tsx` (update `hasSaktiDir` -> `hasAgentsScripts` and `.agents/scripts.json`)
    - `apps/desktop/src/domains/tabs/__tests__/workspace-tabs.test.tsx` (update test description referencing `.sakti/scripts.json`)

---

## 3. Workstream B — Multi-Select `QuestionForm` (`elicitation/create`)

### Server Protocol & Parsing
1. **`packages/server/src/protocol.ts`**
   - Update `QuestionFieldDto`:
     ```ts
     export interface QuestionFieldDto {
       readonly name: string;
       readonly label: string;
       readonly type: "text" | "choice" | "multi_select";
       readonly options?: readonly {
         readonly value: string;
         readonly label: string;
       }[];
       readonly placeholder?: string;
     }
     ```
   - Update `PermissionReplyCommand`:
     ```ts
     export interface PermissionReplyCommand {
       readonly type: "permission.reply";
       readonly permissionId: string;
       readonly optionId: string;
       readonly content?: Readonly<Record<string, string | readonly string[]>>;
     }
     ```
2. **`packages/server/src/hub/chat-hub.ts`**
   - In `elicitationReply` (lines 284-293): widen `content` return type to `Readonly<Record<string, string | readonly string[]>>` so arrays pass through verbatim.
   - In `parseQuestionFields` (lines 1192-1235):
     ```ts
     const isMultiArray =
       property.type === "array" && Array.isArray(property.items?.enum);
     const rawOptions = isMultiArray
       ? property.items?.enum
       : Array.isArray(property.enum)
         ? property.enum
         : Array.isArray(property.items?.enum)
           ? property.items.enum
           : undefined;
     const type =
       options === undefined || options.length === 0
         ? "text"
         : isMultiArray
           ? "multi_select"
           : "choice";
     ```
   - Ensure Zod/type guards in `chat-server.ts` WS `permission.reply` handling (if any beyond `isClientCommand`) preserve string arrays.

### Desktop State & UI
1. **`apps/desktop/src/domains/chat/types.ts` & `apps/desktop/src/domains/chat/stores/chat-store.ts`**
   - Update client `QuestionField` / `answerQuestion` signature so `answers` accepts `Record<string, string | readonly string[]>`.
2. **`apps/desktop/src/domains/chat/components/chat-view.tsx` (`QuestionForm`, lines 764-836)**
   - Initialize `answers` signal as `Record<string, string | readonly string[]>`:
     - `multi_select` starts as `[] as string[]` (allows 0..N selections).
     - `choice` starts as `field.options?.[0]?.value ?? ""`.
     - `text` starts as `""`.
   - Render `type === "multi_select"` as a flex-wrap row of interactive toggle chips (using semantic `<button type="button">` with `aria-pressed={selected ? "true" : "false"}`):
     - Unselected class: `"border-border bg-secondary text-muted-foreground hover:bg-accent hover:text-foreground inline-flex cursor-pointer items-center gap-1.5 rounded border px-2 py-1 font-mono text-[11px] transition-colors"`
     - Selected class: `"border-primary bg-primary/15 text-foreground inline-flex cursor-pointer items-center gap-1.5 rounded border px-2 py-1 font-mono text-[11px] transition-colors"`
     - Include a subtle check mark (`<FiCheck aria-hidden="true" size={11} />`) when selected.
   - Keep `choice` (`<select>`) and `text` (`<input>`) working unchanged.

---

## 4. Workstream C — Onboarding Mission (`phase: "onboarding"`, `workflow: "onboarding"`)

### Schema, Protocol & Snapshot
1. **`packages/server/src/protocol.ts`**
   - `export type MissionPhase = "onboarding" | "specify" | "build" | "review" | "done";`
   - `export type MissionWorkflow = "full" | "hotfix" | "onboarding";`
   - `MissionAction`: add `| "start_onboarding"`.
2. **`packages/server/src/db/schema.ts`**
   - Update `workspaces.phase` Drizzle enum: `["onboarding", "specify", "build", "review", "done"]`.
   - Update `workspaces.workflow` Drizzle enum: `["full", "hotfix", "onboarding"]`.
3. **`packages/server/src/history/history-store.ts`**
   - Update `asOptionalWorkflow` (line 591):
     ```ts
     const asOptionalWorkflow = (value: unknown): MissionWorkflow | undefined =>
       value === "full" || value === "hotfix" || value === "onboarding" ? value : undefined;
     ```
   - Ensure workspace row mapper preserves `phase: "onboarding"` cleanly (`asPhase` / cast).
4. **`packages/server/src/mission/orchestration-snapshot.ts`**
   - Add `onboarding` to `PHASE_TO_GRAPH_PHASE` (`"specify"` or `"done"` fallback), `WORKER_STATUS_BY_PHASE` (`"waiting"`), `VERIFY_STATUS_BY_PHASE` (`"waiting"`) so `Record<MissionPhase, ...>` compiles strictly. (Desktop hides DAG for `workflow === "onboarding"`.)

### MCP Tool Surface & Prompts
1. **`packages/server/src/mission/mission-service.ts`**
   - Update `TransitionMissionInput`:
     ```ts
     export interface TransitionMissionInput {
       readonly to: "build" | "review" | "done";
       readonly specSummary?: string | undefined;
       readonly branchName?: string | undefined;
       readonly workflow?: MissionWorkflow | undefined;
       readonly summary?: string | undefined;
     }
     ```
2. **`packages/server/src/mcp/tools.ts` & `packages/server/src/mcp/mcp-server.ts`**
   - In `transitionMissionTool`:
     - `to`: `{ enum: ["build", "review", "done"], type: "string" }`
     - Add optional `summary: { type: "string", description: "Concise Markdown summary when completing an onboarding Mission (to: 'done')." }`
   - Update `transitionMissionTool.description` to document `to: "done"` for onboarding Missions.
   - In `mcp-server.ts` (`case "transition_mission"`):
     - Accept `to === "build" || to === "review" || to === "done"`.
     - Reject invalid `to` with `'transition_mission requires to: "build" | "review" | "done"'`.
     - Pass optional `summary: optionalString(input.args.summary)` to `executor.transitionMission`.
3. **`packages/server/src/mission/plan-whitelist.ts`**
   - In `resolvePreToolUseRole`: when `row.phase === "onboarding"`, return `"unrestricted"` so the onboarding agent can edit code, initialize git, write `AGENTS.md`, write `.agents/scripts.json`, and run checks/tests inside `project.rootPath`.
4. **`packages/server/src/mission/mission-prompts.ts`**
   - Extend `buildMissionDirective` phase union to `"onboarding" | "specify" | "build" | "review"`.
   - Export `buildOnboardingPrompt(context: MissionPromptContext): string` and `onboardingDirectiveLines(baseBranch: string)` instructing the agent to:
     1. Run directly in the project root (`worktreePath`/cwd). Check files, git repo/HEAD state (greenfield empty vs brownfield existing repo), and scan skills in `.agents/skills/` plus installed global skill folders (`~/.agents/skills`, `~/.claude/skills`, `~/.codex/skills`).
     2. Call `ask_question` (`elicitation/create`) with grouped multi-select fields (`type: "array"` with `items: { enum: [...] }`) when available, asking preferred skills per phase (`Plan`, `Specify`, `Build`, `Verify`) plus whether the user wants a brief guided discovery interview (e.g. `$grill-with-docs` / `$grilling`) before writing files.
     3. For greenfield folders: clarify language/stack, bootstrap initial files if desired, initialize git (`git init`) if missing, and scaffold starter scripts.
     4. Author `AGENTS.md` (conventions, build/test commands, and the per-phase **Workflow Skills** mapping) and required `.agents/scripts.json` (`dev`, `check`, `test`, etc.), verify scripts work cleanly, and create an initial commit if there was none.
     5. Finish by calling `transition_mission({ "to": "done", "summary": "<concise Markdown summary of setup & skill preferences>" })`.

### Server Hub & HTTP Routes
1. **`packages/server/src/hub/chat-hub.ts`**
   - Update `roleDirectiveForRow`: add `if (row.phase === "onboarding") { return buildMissionDirective("onboarding", ...); }`.
   - Implement `startOnboarding(planWorkspaceId: string)`:
     1. Verify `planWorkspaceId` is `kind === "plan"` and load its `project`.
     2. Check existing project workspaces for any non-archived Mission with `workflow === "onboarding"` and `status !== "done"`:
        - If found, broadcast `projects_changed` (`mission_updated`) and return `{ mission: existing }` without spawning duplicate Missions or overwriting its session.
     3. Allocate unique workspace id `${project.id}:project-onboarding` (suffix `-2`, `-3`, ... on id collision; use `allocateMissionId` helper).
     4. Resolve `currentBranch = resolveCurrentBranch(project.rootPath) ?? project.defaultBranch ?? "main"`.
     5. Insert workspace row:
        - `kind: "mission"`, `name: "Project Onboarding"`, `branch: currentBranch`, `baseBranch: currentBranch`, `worktreePath: null`, `phase: "onboarding"`, `workflow: "onboarding"`, `status: "in_progress"`, `goal: "Set up git, AGENTS.md, .agents/scripts.json, and workflow skill preferences."`.
     6. Apply Build/unrestricted role config (`if (!(yield* overridesProfileFor(missionId))) yield* applyRoleConfig(missionId, "build")`).
     7. Broadcast `projects_changed` (`mission_created`), launch first turn (`startMissionTurn(missionId, buildOnboardingPrompt(...))`), return `{ mission: createdRow }`.
   - Update `transitionMission(workspaceId, input)`:
     - Handle `input.to === "done"`:
       - Require `row.phase === "onboarding"` (else reject `"invalid_transition"`, `'transition_mission({ to: "done" }) is only valid for onboarding Missions'`).
       - Update Mission row: `phase: "done"`, `status: "done"`, `pendingApproval: null`, `specSummary: input.summary?.trim() ?? row.specSummary`.
       - Enqueue Plan progress digest (`workflow: "onboarding"`, `outcome: "done"`, `summary: updated.specSummary`).
       - Broadcast `projects_changed` (`mission_updated`, `workspaceId`) and return `updated`.
   - Add safety guards:
     - `approveBuild`: reject if `row.workflow === "onboarding"` (`"invalid_transition"`).
     - `completeMerge`: reject if `row.workflow === "onboarding"` (`"invalid_transition"`).
     - `archiveMission`: check `if (row.worktreePath !== null && row.worktreePath !== project.rootPath)` before `archiveMissionWorktree`.
   - Add `"start_onboarding"` case to `missionAction(workspaceId, action, options)`.
2. **`packages/server/src/server/chat-server.ts`**
   - Add `"start-onboarding": { action: "start_onboarding", route: "start-onboarding" }` to `MISSION_ACTION_ROUTES`.
   - Update the regex on line 900 to include `start-onboarding`!

### Desktop Onboarding Card, Store & Mission Chrome
1. **`apps/desktop/src/shared/lib/server-api.ts` & `apps/desktop/src/domains/workspace/stores/workspace-store.ts`**
   - Add `"start-onboarding"` to `MissionActionRoute`.
   - Export `startOnboardingMission = (planId: string): Promise<void> => performMissionAction(planId, "start-onboarding", { activateCreatedMission: true });`.
2. **`apps/desktop/src/app.tsx`**
   - Remove `<OnboardingBanner />` from `Home`.
3. **`apps/desktop/src/domains/project/components/onboarding-banner.tsx`**
   - Refactor to `OnboardingCard` (also keep exporting `OnboardingBanner` alias if needed or update imports cleanly in `chat-view.tsx` & tests).
   - Hide when `activeWorkspace().type !== "plan"`, when `status` is `undefined`, when `!needsOnboarding(status)`, when dismissed locally for that workspace, OR when an active `workflow === "onboarding"` Mission already exists (unless user clicks it in sidebar).
   - Dock inside `<div class="px-6 pt-2"><div class="mx-auto max-w-[720px]">...</div></div>` in `chat-view.tsx` directly above `<MissionActions />`.
   - Match `ApproveMissionCard` markup verbatim (`border-border bg-card flex flex-col gap-2.5 rounded-lg border px-3.5 py-3`):
     - Header: `<span class="bg-primary/15 text-primary inline-flex h-5 w-5 shrink-0 items-center justify-center rounded">` (`<FiTerminal size={12} />`), `<span class="text-foreground text-xs font-semibold">Project onboarding</span>`, `<span class="text-muted-foreground text-[11px]">Workspace setup</span>`, right-aligned mono pill listing missing artifacts.
     - Body: concise 2-line explanation (`text-muted-foreground text-xs leading-relaxed`).
     - Footer: `border-border/70 flex flex-wrap items-center justify-between gap-2 border-t pt-2` -> missing summary on left; `Dismiss` (`secondaryButtonClass`) + `Run onboarding` (blue `bg-primary border-primary text-white` button triggering `void startOnboardingMission(workspaceId())`) on right.
4. **`apps/desktop/src/domains/workspace/components/orchestrator-dag.tsx`**
   - Already checks `current.phase === "build" || current.phase === "review"`, so `phase === "onboarding"` stays hidden cleanly. Add explicit unit test verifying `OrchestratorDag` renders empty for `workflow: "onboarding"`.
5. **`apps/desktop/src/domains/workspace/components/workspace-sidebar.tsx` & `mission-actions.tsx`**
   - In `MissionItem` (`workspace-sidebar.tsx`): if `props.mission.workflow === "onboarding"`, show `onboarding` as the compact sub-label instead of a worktree branch slug.
   - In `mission-actions.tsx` / Mission controls: `phase === "onboarding"` never renders `ApproveBuildCard` or `Merge`, and shows a clean compact action bar / **Mark Done** button while `in_progress` (and **Archive** once `done`).

---

## 5. Workstream D — Silent Plan Progress Digests (`<system_progress_update>`)

### Database & History Store
1. **`packages/server/src/db/db.ts`**
   - Add Migration `13` (`plan-progress-updates`):
     ```sql
     CREATE TABLE IF NOT EXISTS plan_progress_updates (
       id TEXT PRIMARY KEY,
       project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
       mission_id TEXT NOT NULL,
       payload_json TEXT NOT NULL,
       created_at TEXT NOT NULL,
       delivered_turn_id TEXT
     );
     CREATE INDEX IF NOT EXISTS idx_plan_progress_pending
       ON plan_progress_updates(project_id, delivered_turn_id, created_at);
     ```
2. **`packages/server/src/db/schema.ts`**
   - Add Drizzle `planProgressUpdates` table definition matching Migration 13.
3. **`packages/server/src/history/history-store.ts`**
   - Export `MissionProgressDigest` interface and methods:
     - `enqueuePlanProgressUpdate(input: { projectId: string; missionId: string; digest: MissionProgressDigest }): Effect.Effect<void, HistoryError>`
     - `listUndeliveredPlanProgressUpdates(projectId: string): Effect.Effect<readonly (MissionProgressDigest & { readonly id: string })[], HistoryError>`
     - `listRecentPlanProgressUpdates(projectId: string, limit: number): Effect.Effect<readonly MissionProgressDigest[], HistoryError>`
     - `markPlanProgressUpdatesDelivered(ids: readonly string[], turnId: string): Effect.Effect<void, HistoryError>`

### Generation, Outbound Prompt Framing & UI Hiding
1. **`packages/server/src/worktree/git.ts`**
   - Add `gitDiffStat(dir: string, baseBranch: string, headBranch: string): string | null` running `git diff --stat <base>..<head>` (bounded/truncated cleanly e.g. 20 lines) failing soft to `null`.
2. **`packages/server/src/mission/mission-prompts.ts`**
   - Add pure `formatPlanProgressUpdateXml(digests: readonly MissionProgressDigest[]): string`:
     ```ts
     export const formatPlanProgressUpdateXml = (
       digests: readonly MissionProgressDigest[],
     ): string => {
       if (digests.length === 0) {
         return "";
       }
       const entries = digests.map((d) => [
         `  <mission id="${escapeXmlAttr(d.missionId)}" name="${escapeXmlAttr(d.name)}" workflow="${d.workflow}" outcome="${d.outcome}" branch="${escapeXmlAttr(d.branch ?? "")}" base="${escapeXmlAttr(d.baseBranch ?? "")}">`,
         ...(d.goal ? [`    Goal: ${d.goal}`] : []),
         ...(d.summary ? [`    Summary: ${d.summary}`] : []),
         ...(d.diffStat ? [`    DiffStat:\n${d.diffStat}`] : []),
         "  </mission>",
       ].join("\n"));
       return [
         '<system_progress_update note="Background progress report from completed Missions — NOT a user request. Update your project context silently and respond ONLY to Current user message.">',
         ...entries,
         "</system_progress_update>",
       ].join("\n");
     };
     ```
   - Update `buildPlanDirective(context)` to accept optional `recentProgress?: readonly MissionProgressDigest[]` so freshly spawned/restarted Plan sessions also see recent completed Missions in system instructions.
3. **`packages/server/src/hub/chat-hub.ts`**
   - Enqueue progress digests on all three Mission completion paths:
     1. `completeMerge`: compute `diffStat` using `gitDiffStat(project.rootPath, baseBranch, row.branch)` **before** calling `archiveMissionWorktree`; after merge succeeds, enqueue `outcome: "merged"`.
     2. `markDone`: compute `diffStat` when `row.branch && row.baseBranch`, enqueue `outcome: "done"`.
     3. `transitionMission({ to: "done" })` (onboarding): enqueue `workflow: "onboarding"`, `outcome: "done"`, `summary`.
   - In `attemptTurn(workspaceId, turnId, text, turnOptions)` (lines 2977-2983):
     - Keep `historyStore.createTurn(workspaceId, text)` and `turn.ack.userText` completely untouched (`text` only!).
     - When `workspaceRow.kind === "plan"` and `!text.trim().startsWith("/")`:
       - Read `undelivered = yield* Effect.orDie(historyStore.listUndeliveredPlanProgressUpdates(workspaceRow.projectId))`.
       - Compute `outboundText = undelivered.length === 0 ? text : `${formatPlanProgressUpdateXml(undelivered)}\n\nCurrent user message:\n${text}``.
       - Only mark delivered (`historyStore.markPlanProgressUpdatesDelivered(ids, turnId)`) after `connection.prompt(outboundText)` runs past dispatch (`!dispatchState.dispatched` handshake failures retry without losing `undelivered`!).
4. **`apps/desktop/src/domains/chat/` (defensive UI strip guard)**
   - Add pure `stripSystemProgressUpdate(text: string): string` helper removing any leading `<system_progress_update[\s\S]*?<\/system_progress_update>\s*(?:Current user message:\s*)?` block cleanly when rendering user messages, with unit test coverage.

---

## 6. Worker Execution Split (Orca / `mistral-vibe`) & Acceptance Verification

If spawning sequential/isolated workers via `orca-ide`, assign clean non-overlapping slices:

1. **Worker 1 — `.sakti/` -> `.agents/` Migration + Migration 13 DB/Store**
   - Scope: `scripts-config.ts`, `script-runner.ts`, `workspace-context.ts`, `onboarding.ts`, `protocol.ts` (`OnboardingStatusDto`, `MissionPhase`, `MissionWorkflow`, `MissionAction`, `QuestionFieldDto`, `PermissionReplyCommand`), `db.ts`, `schema.ts`, `history-store.ts`, `plan-whitelist.ts`, `PRODUCT.md`, plus matching tests.
   - Verify: `pnpm --filter @sakti-code/server build && pnpm vp test packages/server/src/__tests__/workspace-context.e2e.test.ts packages/server/src/__tests__/projects-scripts.e2e.test.ts packages/server/src/mission/__tests__/plan-whitelist.test.ts`
2. **Worker 2 — Onboarding Mission + Plan Progress Injection (Server)**
   - Scope: `mcp/tools.ts`, `mcp/mcp-server.ts`, `mission/mission-service.ts`, `mission/mission-prompts.ts`, `mission/orchestration-snapshot.ts`, `worktree/git.ts`, `hub/chat-hub.ts`, `server/chat-server.ts`, plus `plan-mcp-missions.e2e.test.ts` tests.
   - Must verify:
     - `POST /workspaces/:planId/start-onboarding` on greenfield (no git) AND brownfield repos
     - `transition_mission({ to: "done" })` works on `onboarding` and rejects on `specify`/`build`/`review`
     - `archive` on `onboarding` leaves `project.rootPath` untouched
     - `completeMerge` / `markDone` / onboarding `done` enqueues `<system_progress_update>` delivered ONLY on next Plan `session/prompt`, not stored in `turns`, marked delivered afterward
3. **Worker 3 — Desktop UI (`OnboardingCard`, Multi-Select `QuestionForm`, Sidebar/DAG, Strip Guard)**
   - Scope: `apps/desktop/src/app.tsx`, `domains/project/*`, `domains/workspace/*`, `domains/tabs/components/run-menu.tsx`, `domains/chat/*`, plus matching unit tests.
   - Reference [onboarding-progression-mockup.html](onboarding-progression-mockup.html) and `ApproveMissionCard` in `mission-actions.tsx`.
   - Verify: `pnpm typecheck && pnpm build && pnpm --filter @sakti-code/desktop exec vp test run`.

### Final Gate
Run at repo root after merging all slices:
```bash
pnpm vp check --fix
pnpm typecheck
pnpm build
pnpm --filter @sakti-code/desktop exec vp test run
pnpm vp test
```
