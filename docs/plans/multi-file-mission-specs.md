# Multi-File Mission Specs (`.agents/missions/<slug>/`) Implementation Plan

## Objective

Replace the single hardcoded virtual `Plan.md` assumption in `Specify` with standardized, worktree-local Markdown spec/ticket files under `.agents/missions/<slug>/` so skills like `to-spec` and `to-tickets` can write multiple `.md` files natively, teammates inherit spec context on merge, and `hotfix` Missions can still use a lightweight `specSummary`-only fast path while keeping the **Approve to Build** confirmation gate.

## Scope, Couplings & Exemplars

### Server (`packages/server/`)
- **New**: `packages/server/src/mission/spec-files.ts` — `missionSlugFromId`, `missionSpecDirRelative`, `isSpecifyEditablePath`, and `listMissionSpecFiles`.
- **Modified**: `packages/server/src/protocol.ts` — add `MissionSpecFileDto` and `WorkspaceSpecFilesDto`.
- **Modified**: `packages/server/src/mission/plan-whitelist.ts` — allow `specify` file mutations strictly inside `.agents/missions/<slug>/**/*.md`.
- **Modified**: `packages/server/src/hub/chat-hub.ts` — pass `missionSlug` into `evaluatePhasePermission` and `MissionPromptContext`.
- **Modified**: `packages/server/src/mission/mission-prompts.ts` — update `Specify` and `Build` directives for `.agents/missions/<slug>/` (including `missionSlug?: string` on `MissionPromptContext`).
- **Modified**: `packages/server/src/server/chat-server.ts` — add `GET /workspaces/:id/spec-files` route (mirroring `GET /workspaces/:id/branches` at lines 944–956).
- **Tests**:
  - `packages/server/src/mission/__tests__/plan-whitelist.test.ts`
  - New `packages/server/src/mission/__tests__/spec-files.test.ts`
  - `packages/server/src/__tests__/plan-mcp-missions.e2e.test.ts`

### Desktop (`apps/desktop/`)
- **Modified**: `apps/desktop/src/shared/lib/server-api.ts` — add `fetchWorkspaceSpecFiles(workspaceId)`.
- **Modified**: `apps/desktop/src/domains/tabs/components/spec-viewer.tsx` — fetch & render multi-file specs with a compact file switcher bar when `files.length > 1`, falling back to `[{ path: "Plan.md", content: specSummary }]` when no disk files exist.
- **Modified**: `apps/desktop/src/domains/workspace/components/mission-actions.tsx` — update `"Open Plan.md"` button label to `"Open Spec"` (or dynamic when multi-file) and open the spec tab.
- **Tests**:
  - `apps/desktop/src/domains/tabs/__tests__/spec-viewer.test.tsx` (mock `fetchWorkspaceSpecFiles` in `vi.mock(import("~/shared/lib/server-api"))` and test multi-file switching + single-file fallback).
  - `apps/desktop/src/domains/workspace/__tests__/mission-actions.test.tsx` (update button text assertion if it asserts `"Open Plan.md"`).

## Exact Contracts & Invariants

1. **Path Standardization**:
   - `missionSlugFromId(workspaceId)`: if `workspaceId` contains `:`, return the substring after the first `:`; otherwise return `workspaceId`.
   - `missionSpecDirRelative(slug)`: `.agents/missions/${slug}`.
   - `isSpecifyEditablePath(candidatePath, worktreePath, missionSlug)`:
     - Must resolve strictly inside `<worktreePath>/.agents/missions/<missionSlug>/` (reject empty, `..`, absolute escapes, `.git`, `node_modules`).
     - Must end with `.md` (case-insensitive).
   - `listMissionSpecFiles(worktreePath, slug)`:
     - Walks `<worktreePath>/.agents/missions/<slug>/` recursively; returns empty array if directory does not exist.
     - Includes only `.md` files, ignoring symlinks and hidden dotfiles/dirs.
     - `path` is POSIX relative to `.agents/missions/<slug>/` (e.g. `"Plan.md"`, `"spec.md"`, `"tickets/01-db.md"`).
     - Sort order: root-level `Plan.md` / `plan.md` / `spec.md` / `README.md` (case-insensitive) first in that priority order, then lexicographical by POSIX `path`.

2. **Wire DTOs (`packages/server/src/protocol.ts`)**:
   ```ts
   export interface MissionSpecFileDto {
     readonly path: string;
     readonly content: string;
   }

   export interface WorkspaceSpecFilesDto {
     readonly dir: string;
     readonly files: readonly MissionSpecFileDto[];
   }
   ```

3. **HTTP Route (`packages/server/src/server/chat-server.ts`)**:
   - `GET /workspaces/:id/spec-files`:
     - Resolve `location = yield* historyStore.getWorkspaceLocation(workspaceId)`.
     - If `location === null`, return `notFoundResponse(...)`.
     - Return `200` JSON `{ dir: missionSpecDirRelative(slug), files: listMissionSpecFiles(location.cwd, slug) }` with `Access-Control-Allow-Origin: *`.

4. **Confirm Gate Preserved**:
   - Both `full` and `hotfix` workflows continue to stage `pendingApproval: { kind: "approve_build", ... }` when `transition_mission({ to: "build", specSummary })` is called.

## Parallel Worker Split

- **Worker 1 (Server)**: `spec-files.ts`, `protocol.ts`, `plan-whitelist.ts`, `mission-prompts.ts`, `chat-hub.ts`, `chat-server.ts`, plus server unit & e2e tests.
- **Worker 2 (Desktop)**: `server-api.ts`, `spec-viewer.tsx`, `mission-actions.tsx`, plus desktop tests (`spec-viewer.test.tsx`, `mission-actions.test.tsx`).

## Verification Commands

- `pnpm build`
- `pnpm typecheck`
- `pnpm vp test packages/server/src/mission/__tests__/spec-files.test.ts packages/server/src/mission/__tests__/plan-whitelist.test.ts packages/server/src/__tests__/plan-mcp-missions.e2e.test.ts`
- `pnpm --filter @sakti-code/desktop exec vp test run`
