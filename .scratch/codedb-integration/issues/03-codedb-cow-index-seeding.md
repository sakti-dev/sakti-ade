# 03: Hierarchical CoW Index Seeding (`Main -> Mission -> Work Slices`) & Cleanup

**What to build:** Warm the root project `codedb` index on project open, CoW-clone it from **Main → Mission** on Mission creation and **Mission → Work Slices** before parallel Worker fan-out, and clean up worktree index caches when worktrees are removed.

**Blocked by:** 01: CodeDB Binary Provisioner, PATH Composition & Electron Bundling

**Status:** ready-for-agent

- [ ] Add `packages/server/src/codedb/codedb-index.ts` implementing `codedbProjectHash(cwd)` (`Wyhash(0n, canonicalCwd)` as 16 lowercase hex chars), `warmCodedbIndex(cwd)`, `ensureCodedbIndex(cwd, timeoutMs = 15_000)` (single-flight deduplicated), `cloneCodedbIndex(fromCwd, toCwd)` (platform CoW `cp --reflink=auto -r` / `cp -cR` / recursive fallback + rewrite `project.txt` + remove `cli-daemon.lock`), and `pruneCodedbIndex(cwd)`.
- [ ] Trigger `warmCodedbIndex(projectRoot)` non-blockingly when a project is opened/registered in `chat-hub.ts`.
- [ ] On Mission worktree creation (`createMissionWorktree` / `chat-hub.ts`), await `ensureCodedbIndex(projectRoot)` (15 s cap) and CoW-clone `<hash(projectRoot)>` → `<hash(missionWorktree)>`.
- [ ] Before parallel Work Slice fan-out (`dag-scheduler.ts` / `allocateWorkerWorktree` in `branch-integrator.ts`), ensure `<hash(missionWorktree)>` exists once (seeding from root + `codedb status` if missing), then CoW-clone `<hash(missionWorktree)>` → `<hash(workerWorktree)>` for each Worker.
- [ ] Prune `~/.codedb/projects/<hash(worktree)>/` when a Mission or Work Slice worktree is deleted/cleaned up.
- [ ] Add tests in `packages/server/src/codedb/__tests__/codedb-index.test.ts` verifying `Wyhash` hash parity (against `codedb` if installed, plus deterministic vectors), `Main -> Mission -> Worker` cloning, `project.txt` rewrite, `cli-daemon.lock` removal, single-flight wait, and cleanup pruning.
- [ ] `pnpm typecheck` and `pnpm --filter @sakti-code/server test` pass.
