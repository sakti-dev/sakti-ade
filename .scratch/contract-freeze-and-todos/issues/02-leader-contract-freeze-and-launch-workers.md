# 02: Leader Contract Freeze & launch_workers in Max Parallel

**What to build:** Approving a **Mission** with **Max Parallel · Contract-First** transitions to `build` and runs a **Leader** **Contract Freeze** turn on the **Mission** branch instead of spawning **Workers** immediately; the **Leader** writes and typechecks shared contracts and calls the new `launch_workers` Mission MCP tool to commit contracts and fan out parallel **Work Slices** (with a nudge if the turn ends without calling `launch_workers`), and **Specify** is taught to emit `tasks`, `edges`, `ownedPaths`, and `todos`.

**Blocked by:** 01: Contract-Aware Worker Prompt & Mission Branch Auto-Commit

**Status:** ready-for-agent

- [ ] `MissionToolkit` (and stateless JSON-RPC `mcp-server.ts` / `tools.ts` / `mcp-tool-exposure.ts`) exposes `launch_workers({ contractSummary, contractFiles?, tasks?, edges? })`, gated to **Mission** workspaces in `build` phase awaiting **Max Parallel** launch.
- [ ] Calling `launch_workers` auto-commits dirty contract files on `missionBranch`, starts the `max` DAG run anchored at that frozen commit (passing `contractSummary` + `contractFiles`), and clears pending max-build state.
- [ ] `approveDagBuild` with `mode: "max"` persists pending max-build state and starts the **Leader** **Contract Freeze** turn via `buildContractFreezePrompt`; `mode: "dag"` keeps immediate `startDagRun`.
- [ ] If the **Leader** ends its **Contract Freeze** turn without calling `launch_workers` (and without asking a question), `endTurn` nudges the **Leader** to commit & call `launch_workers` or report what is blocking.
- [ ] `specifyDirectiveLines` teaches **Specify** how to emit `tasks`, `edges`, `ownedPaths`, and `todos` on `transition_mission({ to: "build" })`.
- [ ] Verified in `toolkits-schema.test.ts`, `mcp-tools.test.ts`, `mcp-http-server.test.ts`, `agent-context-budget.test.ts`, and `ChatHub` / `plan-mcp-missions.e2e.test.ts`.
