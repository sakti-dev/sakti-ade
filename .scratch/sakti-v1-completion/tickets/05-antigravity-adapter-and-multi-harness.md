---
id: 05-antigravity-adapter-and-multi-harness
status: ready-for-agent
blocked_by:
  - 03-live-acp-config-and-compact
  - 04-plan-mcp-worktrees-and-mission-lifecycle
spec: ../spec.md
---

# 05: Unified ACP Engine, Antigravity (`agy`) Adapter, & Multi-Harness Switching

**What to build:** Replace single-harness `vibe-acp` wiring with a unified `HarnessRegistry` + composable `AcpDialect` architecture supporting both `vibe-acp` and **Antigravity (`agy acp >= 1.5.5`)** side by side: host `~/.gemini` auth with `scrubAntigravityAcpEnvironment`, direct HTTP `/mcp` delivery, conditional `--dangerously-skip-permissions` (with automatic `session/resume` recycle on downgrade), inline `elicitation` / `interaction_` questionnaires, tool field normalization, concurrent `promptSteers` (**Steer** vs **Interrupt & send**), `Plan` per-Mission harness assignment, and mid-workspace harness switching via ADR 0001 SQLite handoff.

**Blocked by:**

- `03: Live ACP configOptions, Context Usage Timeline, & /compact`
- `04: Plan HTTP /mcp, Managed Git Worktrees, & Mission Lifecycle`

**Status:** ready-for-agent

- [ ] `HarnessRegistry` resolves `vibe-acp`, `antigravity` (`agy acp --disable-telemetry`), and test mock harnesses cleanly across candidate paths (guarding against broken PATH binaries and minimal Electron GUI `PATH`), honors SQLite binary overrides, and runs `initialize` preflight checks.
- [ ] `AcpDialect` parameterizes the shared ACP client/session engine (`resumePreference: "load" | "resume"`, standing instructions via `_meta.antigravity.systemPrompt.append` vs first-turn prefix, `promptSteers`, `compactionUsageIsStale`, `clientCapabilities`, `normalizeToolUpdate` mapping `CommandLine`/`Cwd`/`combinedOutput`/`exitCode`, `sessionLost` / `replacesPoisonedSession` patterns, and `_meta["agy.security.warning"]`).
- [ ] `antigravity` launches on host `~/.gemini` credentials with `scrubAntigravityAcpEnvironment` stripping stale Crashpad pipes and unconfigured Google/Gemini/AGY_ACP env vars, and surfaces `-32000 Authentication required` as an actionable `"Sign in with agy --login"` banner.
- [ ] Spawning in `full_access` passes `--dangerously-skip-permissions`, escalating up to `full_access` auto-approves requests cleanly in server (`fullAccessAnswersRequests`, never auto-approving `interaction_` prompts), and downgrading away from a `--dangerously-skip-permissions` process transparently recycles `agy` and restores via `session/resume`.
- [ ] `clientCapabilities: { elicitation: { form: {} } }` enables inline `ask_question` form questionnaires (and `interaction_` permission fallbacks render as questions cleanly without auto-approval); `promptSteers: true` enables concurrent max-2 steering with button label **Steer** (keeping **Interrupt & send** on `vibe-acp`).
- [ ] Composer **Harness** selector and **Plan** `create_mission({ harnessId? })` allow choosing/assigning harnesses; switching an idle workspace's harness tears down only that workspace's subprocess, preserves historical turn provenance (`harness_id`), clears `harness_session_id`, inserts a `"Switched harness to ..."` divider, and seeds the new harness with `buildHandoffSummary`.
- [ ] Server E2E & desktop runtime tests cover both `vibe-acp` and `agy` mock dialects, conditional `--dangerously-skip-permissions` downgrade recycle, HTTP `/mcp` with `server/discover` tolerance, `elicitation`/`interaction_`, concurrent `promptSteers`, `compactionUsageIsStale`, and mid-workspace harness switching.
