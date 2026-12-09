# 01: Contract-Aware Worker Prompt & Mission Branch Auto-Commit

**What to build:** Orchestration runs persist optional `contractSummary` and `contractFiles` metadata, `BranchIntegrator` can auto-commit clean contract changes onto the **Mission** branch before cutting **Worker** worktrees, and `buildWorkerPrompt` injects the **Mission**'s `.agents/missions/<slug>/` spec files, frozen contract pointers, and pre-completion check reminders so **Workers** start with full context.

**Blocked by:** None (can start immediately)

**Status:** ready-for-agent

- [ ] `orchestration_runs` persists nullable `contract_summary` and `contract_files_json` via SQLite migration and `OrchestrationStore`.
- [ ] `commitMissionContractChanges` stages and commits dirty working-tree changes on `missionBranch` (no-op when clean; fails cleanly on merge conflicts or non-git paths).
- [ ] `StartDagRunInput` accepts optional `contractSummary` and `contractFiles`, stores them on the run, and passes them into `buildWorkerPrompt`.
- [ ] `buildWorkerPrompt` includes **Mission** spec file paths (when present), `contractSummary` + `contractFiles` (when present), and a reminder to run relevant checks/tests before committing and calling `complete_task`.
- [ ] Verified in `branch-integrator.test.ts`, `orchestration-store.test.ts`, and `dag-scheduler.e2e.test.ts`.
