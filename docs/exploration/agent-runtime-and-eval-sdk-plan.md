# Unified Agent Runtime & Pure-Blood Eval SDK — Master Implementation Plan (v3)

*(Revised after second adversarial review by Gemini Neon (High) against `apps/host-blood/`, `apps/host/`, and `/tmp/blood-v0.0.25/`.)*

**Status:** Planning only — **no source code changes started.** Waiting for explicit authorization to begin **Wave 0**.

**Grounded in:**
- Toolchain: `blood 0.0.25` (store vintage `#e480e909`)
- Prior exploration: [eta-captain-and-dag.md](./eta-captain-and-dag.md)
- Verified worker playbooks: [agent-runtime-eval/README.md](../blood-rewrite/briefs/agent-runtime-eval/README.md) (canonical shared guide for these waves), [sql-migration/README.md](../blood-rewrite/briefs/sql-migration/README.md), & [blood-rewrite-wave skill](../../.agents/skills/blood-rewrite-wave/SKILL.md)
- Verified package manifest: [package.blood](../../apps/host-blood/package.blood)

---

## 1. Objectives & Scope

1. **Unified Agent Runtime (`apps/host-blood/src/agents/runtime/`):**
   - Fold all **13** Host turn loops (Explore subagent, 6 Verify loops, Worker, Specify Leader, Assessment, Plan/Captain, `plan_run`, and Onboarding) **plus** Pi's standalone `pi_run_codemode_session` loop onto **one** pure-data `AgentSpec` + fluent `AgentBuilder` + `LoopPolicy` + `AgentObserver` + single `run_agent` / `run_agent_tool_free` engine.
   - **Zero-breakage sequencing:** migrate all 13 loops onto `run_agent` **first** using the existing `ProviderCall`/`AcpReply` seam so every wave stays `ok: check`, **then** upgrade the provider seam in **Wave 3.5** when `runner.blood` is the sole loop caller.
   - Ensure **`sakti_codemode` works end-to-end across all three v1 providers (`vibe`, `pi`, and `codex`)** — including Codex's real MCP relay (`mcp_servers.sakti` + `sakti-mcp-stdio`), `thread/start` params, and stripped model catalog.

2. **Pure-Blood Eval SDK & CLI (`apps/host-blood/src/evals/` → `sakti-eval`):**
   - **Code-first in Blood:** zero JSON/YAML/TOML eval definitions; suites, agents, cases, gates, and scorers compile against real host types.
   - **Toolkit `api()` clarity evals:** test `tool_search` (`api()`) definitions under real Psychoscript Code Mode (`ProcessRuntime.Observed` + `agents.Granted` + mocked `ToolDispatcher`).
   - **Specify Leader DAG skill evals:** grade **`seq`, `dag`, and `max`** orchestrations using reconciled pure `pub` validators from `orchestration.blood` and `leader_control.blood`.
   - **Mode × Model benchmarks & single-eval overrides:** swap `--provider`, `--model`, `--thinking`, and judge overrides from the CLI without editing code.
   - **`$0` deterministic replay:** store runs, `zstd`-compressed traces, and grades in `sql` + `sql.sqlite` (`evals.db`) with replay-of-replay `source_run_id` tracking.

---

## 2. Locked Decisions (D1–D8, Revised After Neon Review #2)

### D1. Package Layout — `apps/host-blood/src/evals/` (Single Package for v1)

- **Decision:** Keep the Eval SDK & CLI inside `apps/host-blood/src/evals/` for v1 (no `workspace.blood` split yet).
- **Why:** `apps/host-blood/package.blood` is the only `package.blood` in the repo, links 5 C sources (`process_bridge.c`, `catalog_cache.c`, `iroh_router_cache.c`, `worker_recovery_stop.c`, `lifecycle_socket.c`), declares `ffi.symbols`, and holds 4 transitive `grants`. `blood build host_blood --emit cdylib` only roots `@export` symbols, so `cli/main.blood` does not bloat `libhost_blood.so`. (`dbg(...)` in `src/plan/turns.blood:488` is only a release warning.)
- **Extraction contract (for moving to `apps/sakti-eval/` later):**
  1. `src/evals/**` imports only `pub` symbols from `host_blood.*`.
  2. Zero modules outside `src/evals/**` import `host_blood.evals.*`.
  3. Zero eval-only deps added to `package.blood`.
  4. `cli/main.blood` explicitly `provide`s non-auto-wired services (`std.os.Libc`, `std.tasks.PoolTasks`, `PiLifecycleSocket`) and reads `std.os.args()[0]` as the **first user argument** (not `argv[0]`).

---

### D2. Zero-Breakage Migration Order + Host-Safe Provider Seam (Wave 3.5)

- **Decision (fixed after Neon #2):**
  1. **Migrate all 13 loops onto `run_agent` / `run_agent_tool_free` FIRST** (Waves 0–3) over the existing `ProviderCall`/`AcpReply` seam — zero repo-wide compile breakage, cached `blood check` stays green at every commit.
  2. **Then** execute **Wave 3.5** across `vibe`, `pi`, and `codex` (including Codex's real MCP relay!) when `runner.blood` is the sole loop caller.
- **Why Option B v2 dropped naive raw-frame removal:**
  - **Vibe** (`src/harnesses/providers/vibe/acp.blood:771`, `src/agents/codemode_bridge.blood:420-550`) needs 4 Host-owned contracts preserved:
    1. `_sakti/tools/list` (`LIST_METHOD`) — needs `TurnGrant.tools` (which `RunRequest` lacks).
    2. `TurnGrant.session_id` (`provider_contract.blood:11`) — derived from `[binding, authenticated_session_id]` to fence approval session grants.
    3. `agents.Ledger` invariants — `MAX_CALLS_PER_TURN = 64`, `DuplicateCall`/`ReplayedCall`, `ForgedScope` (rejecting unknown keys in `arguments`), `WrongSession`/`StaleBinding`, `TooLargeCode`, anchored turn deadline + Worker's `ledger.deadline_ms = .None` per-call reset, and JSON-RPC error codes (`-32010`/`-32602`) vs MCP `isError: true`.
    4. Redacted raw frames in `context_capture.blood`.
  - **Pi** (`src/harnesses/providers/pi/{adapter,codemode_bridge}.blood`):
    1. `pi_lifecycle_open` needs `tool_description` + `tool_schema_json` **before spawn** (`lifecycle.mjs` sends `tools/list` during `session_start`).
    2. `PiLifecycleSocket` is an `extern service` — adding it to `ManagedProviders` cascades `needs { PiLifecycleSocket }` into every caller (including `iroh_plan_tick` at `plan_wire.blood:224`).
    3. **Deadlock trap:** `ps_call` (15s in `start`) and `pa_poll_frame` (`wait_ms` in `next`) must multiplex short stdout reads (e.g. `15ms`) with `pi_lifecycle_poll`, holding pending `(client_fd, jsonrpc_id)` in `PiAdapterState` across `next` → `reply`.
    4. `pi_adapter_next` must accept `stopReason: "toolUse"` and empty `answer` when a tool ran.
    5. Preserve `OnboardingRpc` / `PiPreOfferWitness` / `PiSessionBoundary` / `pi_attach_system_prompt` when folding `pi_run_codemode_session`.
  - **Codex** (`src/harnesses/providers/codex/session.blood:641-788`, `apps/host/src/harnesses/providers/codex/mod.rs:344-359`, `apps/host/src/toolkits/mcp.rs:30,51`):
    1. `item/tool/call` is Codex's *dynamic tool* RPC — Rust **always denies it** (`"Call sakti_codemode"`).
    2. Real `sakti.sakti_codemode` is an **MCP server tool** (`mcp_servers.sakti`) via the **`sakti-mcp-stdio`** relay binary talking to a Host `0o600` Unix socket. Over app-server stdio, Codex only emits `item/started` / `item/completed` *notices* — nothing `codex_adapter_reply` can answer over stdio.
    3. `codex_adapter_start` (`codex/session.blood:670-705`) currently sends empty `thread/start {}`, ignoring `model`, `options` (`reasoning_effort`), `history`, and `tool_binding`, and omits `codemode_config` + `strip_model_catalog`.
- **Normalized Host-safe seam (Wave 3.5A):**
  ```blood
  pub enum ToolRequestKind {
      ListTools,                          // Vibe _sakti/tools/list / Pi & Codex MCP tools/list
      CallCodeMode { call_id: str, args_json: str },
  }

  pub struct ProviderToolRequest {
      pub request_id: str,                // provider-local correlation id (JSON-RPC id / socket id)
      pub session_id: Option<str>,        // authenticated session for approval fencing
      pub kind: ToolRequestKind,
      pub raw_frame: Option<str> = .None, // optional redacted audit payload for context_capture
  }

  pub enum ProviderToolReply {
      Ok { request_id: str, result_json: str, is_error: bool, raw_frame: Option<str> = .None },
      ProtocolError { request_id: str, code: i64, message: str, raw_frame: Option<str> = .None },
  }
  ```
  - `runner.blood` executes `agents.Ledger` + `ProviderCodeMode.{catalog, run}` uniformly for **all three providers** (`vibe`, `pi`, `codex`) and enforces session fencing, unknown-key checks (`ForgedScope`), call caps, and JSON-RPC error fidelity!
  - `vibe`, `pi`, and `codex` each keep their native wire framing (`ACP`, `PiLifecycleSocket`, `sakti-mcp-stdio` Unix socket) **100% inside their own adapter**.
  - **Result:** after Wave 3.5 completes, **`sakti_codemode` runs identically on `vibe`, `pi`, and `codex`** through `run_agent` and `sakti-eval`.

---

### D3. Consistent `AgentBuilder` & `ProviderCapabilities`

- **Decision:** Single fluent `AgentBuilder` (`src/agents/runtime/builder.blood`) backed by `ProviderCapabilities` per provider (not `Catalog.ManagedVibe.validate`, which currently rejects any Vibe model not in `custom_models` at `agents/catalog.blood:183-191`).
- **Exact capability differences captured (not hidden):**
  - **`vibe`:** up to 8 options, `thinking_key: "thinking"` (`vibe/worker_session.blood:8`), `MAX_PROMPT_BYTES = 262_144`, `MAX_REPLY_BYTES = 32_768`, token-validated model IDs.
  - **`pi`:** requires `provider/model` (`pi_split_model`) or custom model; max 1 option; `thinking_values = ["off", "minimal", "low", "medium", "high", "xhigh", "max"]` (`pi/session.blood:96-101`); rejects `temperature`/`seed`.
  - **`codex`:** token-checked model ID (`codex_valid_token`); max 1 option; `thinking_key: "model_reasoning_effort"`; `thinking_values = ["minimal", "low", "medium", "high", "xhigh"]` (`managed_adapter.blood:189` — **no `"off"` or `"max"`**); rejects `temperature`/`seed`.
- **`"vibe"` vs `"mistral-vibe"` mapping:** `vibe/acp.blood:17` and `agents/catalog.blood:4` use `"vibe"`, while `leader_control.blood:204-206` (`lc_valid_worker`) only accepts `"mistral-vibe" | "pi" | "codex" | "antigravity"`. Provide one explicit helper `provider_to_leader_worker_id(ProviderKind) -> str` (or accept `"vibe"` in `lc_valid_worker`) so Specify DAG evals never reject `"vibe"`.
- **Builder ergonomics:** store `AgentBuilder` inside `EvalTarget` (or provide `AgentBuilder.from_spec`) so CLI overrides clone, patch, and re-`.build()` cleanly. Use `move self` chaining (note conditional helper style for `if model is .Some(m) { b = b.model(m) }`). Fail fast with typed `BuildError` on any unsupported knob — never silently drop parameters.

---

### D4. Wave 3.5 — `RunUpdate.Usage` Without Double-Counting

- **Verified provider wire formats (Rust host refs):**
  - **Vibe** (`session/update` `usage_update`): emits `{ used, size }` — **context-window occupancy snapshot**, NOT per-turn input/output tokens or cost!
  - **Codex** (`thread/tokenUsage/updated`, currently swallowed at `codex/session.blood:861-876`): emits `{ last: {...}, total: {...}, modelContextWindow }` with **no `cost_usd`**; `total` is **cumulative across the thread** (must overwrite, never sum!).
  - **Pi** (`message_end` `message.usage`): emits `{ input, output, cacheRead, cacheWrite, totalTokens }` — **delta per assistant message**.
- **Exact `RunUpdate.Usage` contract:**
  ```blood
  @derive(Copy, Eq)
  pub enum UsageMode {
      Delta,                              // add to running total (Pi)
      Cumulative,                         // replace running total (Codex `total`)
      ContextSnapshot,                    // track peak/latest occupancy only (Vibe `used`/`size`)
  }

  pub struct UsageSample {
      pub mode: UsageMode,
      pub input_tokens: u64,
      pub output_tokens: u64,
      pub cached_tokens: u64,
      pub context_used_tokens: Option<u64> = .None,
      pub context_size_tokens: Option<u64> = .None,
      pub cost_usd: Option<f64> = .None,
  }
  ```
- **Rules:**
  - `runner.blood` handles `.Delta` (sum), `.Cumulative` (overwrite), and `.ContextSnapshot` (update `context_used_tokens` without corrupting token totals!).
  - Set `has_usage: true` only when at least one `Delta`/`Cumulative` sample arrived (separating "measured 0" from "no token usage emitted").
  - **Do NOT count `.Usage` toward `max_frames`** (prevents chatty usage notices from killing Worker runs).
  - Treat `.Usage` as a progress frame for `IdleMs`.
  - Guard `cost_usd` with `std.f64.is_finite`.

---

### D5. Full Migration of All 13 Turn Loops (Waves 2–3)

- Includes **Plan's 13th loop** missed earlier: `src/transport/plan/plan_wire.blood:171-220` (`plan_run`, wrapping `plan.pump` with `run_is_active` + 30s timeout).
- Preserves `plan/turns.blood:374` and `projects/onboarding/session.blood:395` (`run_to_end` helpers).
- **Wave 0 observer contract additions:**
  - `ObserverAction` adds **`StopCompleted`** and **`StopUnavailable`** (so Plan's `save_delta` recovery into `.Finished(committed)` or `.Unavailable` doesn't smuggle terminal states through `StopFailed`).
  - Named Assessment checkpoints frozen in Wave 0: **`"loop_top"`**, **`"before_tool_call"`**, **`"before_completed"`** (distinguishing `StopCancelled` vs `StopStale`).
  - Extract `onboarding.apply_update` from `onboarding.pump_bound` (`projects/onboarding/session.blood:271`) so Onboarding stops calling `Adapter.next` internally.
  - Note intentional tightening on `multi_verify.blood:712` (`mv_review_turn_tools` currently ignores `TextDelta` reply-limit checks; applying `Fail("reply_too_large")` aligns it with `review.blood:330`).

---

### D6. `Judge.Agent(spec)` — Zero `curl`, Zero Pre-Alpha TLS

Mandatory 6-layer safety model inside `src/evals/providers.blood`:
1. **Fresh `ManagedProviders`** inside each judge call (never share a mutex with target trials).
2. **Tool-free execution** via `run_agent_tool_free` + `NoopAgentObserver` + `ToolCallPolicy.Fail { code: "judge_tool_denied" }`.
3. **Private empty cwd:** `std.Uuid.v4()` (`needs { std.sys.Random }`, catch `std.os.Errno`) + `std.sys.Fs.create_dir_mode(dir, 0o700)` + `defer { std.sys.Fs.remove_tree(dir) ?? () }` (NOT `std.test.TempDir` — `test` is a keyword; test helper is `std.r#test.TempDir`). Disable native tools **per provider**:
   - **Pi:** existing `pi_no_tools_launch_args()`.
   - **Codex:** `codemode_config` + `strip_model_catalog` (delivered in Wave 3.5D!).
   - **Vibe:** private `VIBE_HOME` config + `session/request_permission` denial.
4. **Post-encode prompt size guard:** `vibe/acp.blood:265-277` JSON-escapes the prompt a **second time** before checking `blocks.len() > 262_144`. Cap raw prompt at **`<= 128 KiB` (`131_072` B)** AND assert the **encoded `prompt_blocks` length `<= 262_144` B** (with explicit `[truncated N bytes]` markers keeping error/failure lines). Respect Vibe's `32_768` B reply cap.
5. **Prompt-injection defense:** JSON-escape the transcript inside a per-call random nonce delimiter (`<TRANSCRIPT_{nonce}>...</TRANSCRIPT_{nonce}>`) marked as untrusted data.
6. **Strict line-anchored fenced-JSON parsing:** match line-anchored ```` ```json\n ```` / `\n```` ` ```` (resilient to triple-backticks inside `"reason"` strings), decode with `@std.Json(deny_unknown_fields)`, check `std.f64.is_finite(score)`. Any parse error, extra/missing fence, or timeout yields **`Verdict.Unknown`** — **never** `.Pass`.

---

### D7. CLI Runtime Model Overrides & Replay Semantics

- Flags on `sakti-eval run`:
  ```text
  --provider <vibe|pi|codex>
  --model <model-id>
  --thinking <level>
  --judge-provider <vibe|pi|codex>
  --judge-model <model-id>
  --judge-thinking <level>
  ```
- **Precedence:**
  1. Start from `--target <id>` (or all `Suite.targets` if omitted).
  2. With `--target <id>`: clone `AgentBuilder`, apply overrides, re-`.build()`.
  3. Without `--target`: synthesize **1** ad-hoc `AgentSpec` using the suite's default role/limits. *(Note: `{seq, dag, max}` are **`Case`s**, not `EvalTarget`s — so one ad-hoc target still runs all three modes.)*
  4. Switching `--provider` without `--model` clears the previous target's model.
  5. `--judge-*` overrides Tier 3 independently (ignored with `--no-judge`).
  6. Persist effective target & judge `(provider, model, thinking)` in `evals.db`. `diff` warns on any mismatch.
- **Replay join contract (frozen in Wave 4.0):** replay creates a new `runs` row (`mode = 'replay'`, `source_run_id = <orig>`) and new `grades` rows referencing the original `trial_id`s (**no duplicate `trace_blob` rows**). `diff` walks `source_run_id` chains (including replay-of-replay!) to load the underlying `trials`.

---

### D8. Blood `0.0.25` Verified Constraints

| Area | Verified Rule |
| --- | --- |
| **`Copy` vs `str`** | `str` is owned affine — **NOT `Copy`**. Never put `@derive(Copy, ...)` on structs/enums holding `str` (use `@derive(Eq)` or a `Copy` error-code enum). |
| **Default layers & `needs`** | Default layers auto-wire **only** at top-level `main()`, never in helpers, tests, or `@export` (`iroh_plan_tick`). Keep `ProcessRuntime` / `execute_process*` untouched (provide `CodeModeObserver.Noop` internally) and add **`ProcessRuntime.Observed`** / `execute_process_observed`. |
| **`for_n_bounded` parallelism** | `std.tasks.for_n_bounded<T: std.Portable>(n, max_concurrency, f: \|u64\| -> T from {}) -> Vec<T> needs { Tasks } requires max_concurrency > 0u64`. Closure runs under `BodyAmbient.Parallel`, cannot `fails`, and cannot capture non-`shareable` services (`sql.sqlite.Open`, `EvalStore`, `TargetExec`, `Judge`). Run trials with per-task providers, return `Result<TrialOutcome, EvalError>`, and flush to shared `sql.sqlite.Open` **after** `for_n_bounded` returns. Enforce `--concurrency >= 1`. |
| **Database & retry** | Use `sql` + `sql.sqlite` (`@derive(sql.Row)`, `host_blood.db.db_open_options()`). `sql.tx_retry_write(attempts, \|mut tx\| -> Result<T, sql.Error> from { ... })` — closure **must** return `Result<T, sql.Error>` via `try { ... }`. Zero direct `bsqlite`. |
| **Compression** | Lock v1 to **`std.compress.zstd.{compress, decompress}`** with explicit `max_out = 16 MiB` (keep `trace_codec` column for forward compat). |
| **Layers & mutation** | Layers cannot capture `mut` borrows (use linear `Shared<Mutex<T>>`) and cannot widen `fails` (use `ObserverAction`). |
| **Pure-data graders** | Keep `Gate` and `Scorer` as pure data enums (no `fn(T) -> R` inside `Eq`/`Json` enums). |
| **Float & time** | Plain `struct UnitScore { pub value: f64 }` + `clamp`; guard all computed `f64` with `std.f64.is_finite`; monotonic elapsed `ts_ms` on `TraceEvent`, Unix epoch ms on DB rows. |
| **Live evals** | Run via **`blood run host_blood.evals.cli.main -- ...`** (never `blood test`, which caches verdicts). |
| **Git metadata** | Handle non-git checkouts gracefully (`git_sha = "unknown"`, `git_dirty = true`). |
| **Build limits** | No direct `cargo check/build/test/nextest` (use Forge inside `nix develop`, `--jobs 2`). At most **1** Blood build/test process per checkout at a time. |

---

## 3. Exact Core Contracts

### 3.1 Wave 0: `src/agents/runtime/{spec,observer,trace}.blood`

```blood
namespace host_blood.agents.runtime

@derive(std.Json, Copy, Eq)
pub enum AgentRole {
    Plan, Specify, Worker, Verify, Explore, Onboarding, Assessment, Judge,
}

@derive(Copy, Eq)
pub enum TimeoutMode {
    TotalMs(u64),
    IdleMs(u64),
}

// NO `Copy` — `str` is owned affine in Blood 0.0.25!
@derive(Eq)
pub enum ReplyLimitMode {
    Fail { code: str },
    TruncateChars(u64),
}

@derive(Eq)
pub enum CodeModePolicy {
    Ignore,
    Fail { code: str },
    DispatchObserver,
}

@derive(Eq)
pub enum ToolCallPolicy {
    Allow,
    Fail { code: str },
}

pub enum ObserverAction {
    Continue,
    StopCancelled,
    StopStale,
    StopCompleted,                      // Plan save_delta recovered -> finished
    StopUnavailable,                    // Plan save_delta recovered -> unavailable
    StopFailed { code: str },
}
```

Two runner entrypoints:
- **Waves 1–3** (existing seam): `run_agent` (`needs { Adapter, AcpReply, ProviderCodeMode, AgentObserver, std.sys.Clock }`) and `run_agent_tool_free` (`needs { Adapter, AgentObserver, std.sys.Clock }`).
- **Wave 3.5** (upgraded Host-safe seam): switches `AcpReply` → `ProviderToolReply` + `agents.Ledger` inside `runner.blood` (single caller!).

### 3.1b `ProviderCapabilities` & `AgentBuilder` (Wave 1C)

```blood
@derive(std.Json, Copy, Eq)
pub enum ProviderKind { Vibe, Pi, Codex }

pub struct ProviderCapabilities {
    pub provider: ProviderKind,
    pub supports_codemode: bool,
    pub supports_thinking: bool,
    pub thinking_key: str,               // e.g. "thinking" (Vibe/Pi) | "model_reasoning_effort" (Codex)
    pub thinking_values: Vec<str>,       // Pi: off..max | Codex: minimal..xhigh (no off/max)
    pub supports_usage: bool,
    pub supports_sampling_params: bool,  // false for Pi & Codex
    pub max_options: u64,                // Vibe: 8 | Pi, Codex: 1
    pub max_prompt_bytes: u64,           // Vibe: 262_144 (post-encode)
    pub max_reply_bytes: u64,            // Vibe: 32_768
}
```

### 3.2 `src/evals/store.blood` SQLite Schema (Wave 4A)

```sql
CREATE TABLE IF NOT EXISTS schema_meta (
    version INTEGER PRIMARY KEY
);

CREATE TABLE IF NOT EXISTS runs (
    run_id TEXT PRIMARY KEY,
    tag TEXT UNIQUE,                    -- SQLite allows multiple NULLs
    suite_id TEXT NOT NULL,
    mode TEXT NOT NULL,                 -- 'live' | 'replay'
    source_run_id TEXT REFERENCES runs(run_id),
    git_sha TEXT NOT NULL,
    git_dirty INTEGER NOT NULL,
    skill_bundle_hash TEXT NOT NULL,
    policy_hash TEXT NOT NULL,
    tool_catalog_hash TEXT NOT NULL,
    judge_provider TEXT,
    judge_model TEXT,
    judge_thinking TEXT,
    trials_k INTEGER NOT NULL,
    created_at_ms INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS trials (
    trial_id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL REFERENCES runs(run_id),
    target_id TEXT NOT NULL,
    case_id TEXT NOT NULL,
    trial_index INTEGER NOT NULL,
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    thinking TEXT,
    termination TEXT NOT NULL,
    duration_ms INTEGER NOT NULL,
    has_usage INTEGER NOT NULL,
    input_tokens INTEGER NOT NULL,
    output_tokens INTEGER NOT NULL,
    cached_tokens INTEGER NOT NULL,
    cost_usd REAL NOT NULL,
    trace_schema_version INTEGER NOT NULL,
    trace_codec TEXT NOT NULL,          -- 'zstd' (v1 locked)
    trace_blob BLOB NOT NULL,
    created_at_ms INTEGER NOT NULL,
    UNIQUE (run_id, target_id, case_id, trial_index)
);
CREATE INDEX IF NOT EXISTS idx_trials_run_id ON trials(run_id);

CREATE TABLE IF NOT EXISTS grades (
    grade_id INTEGER PRIMARY KEY AUTOINCREMENT,
    run_id TEXT NOT NULL REFERENCES runs(run_id),
    trial_id TEXT NOT NULL REFERENCES trials(trial_id),
    grader_name TEXT NOT NULL,
    tier TEXT NOT NULL,                 -- 'trace' | 'toolkit' | 'dag' | 'judge'
    is_gate INTEGER NOT NULL,
    score REAL NOT NULL,
    verdict TEXT NOT NULL,              -- 'pass' | 'fail' | 'unknown'
    reason TEXT NOT NULL,
    evidence_seqs_json TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_grades_run_trial ON grades(run_id, trial_id);
```

---

## 4. All 13 Role-Loop Migration Matrix (+ Pi Socket Loop)

| # | Loop | File | Key contract |
| --- | --- | --- | --- |
| 1 | Explore subagent | `src/toolkits/subagents/dispatch.blood:981-1034` | `TruncateChars(MAX_REPLY_CHARS)`, empty fails in `on_completed` |
| 2–3 | Verify (tool-free ×2) | `src/missions/verify/review.blood:241`, `multi_verify.blood:624` | `run_agent_tool_free`, `Fail("tool_not_permitted")`, `Fail("reply_too_large")` |
| 4–5 | Verify (tool-enabled ×2) | `src/missions/verify/review.blood:317`, `multi_verify.blood:707` | `run_agent`, `Fail("reply_too_large")` *(tightens `multi_verify.blood:712`)* |
| 6–7 | Verify (initial/follow-up ×2) | `src/missions/verify/initial_run.blood:506`, `follow_up_run.blood:80` | `run_agent_tool_free`, `Fail("invalid_response")`, `StopStale` / `StopFailed("store_unavailable")` |
| 8 | Worker | `src/workers/run.blood:399-467` | `IdleMs(55_000)`, `reset_ledger_deadline_per_call: true`, `max_frames: 8192` (excludes `.Usage`), `Fail("reply_too_large")`; outer `run_graph_exchanges` untouched |
| 9 | Specify Leader | `src/missions/specify/run.blood:871-908` | `StopFailed("store_unavailable")`, `StaleAttempt`→`StopCancelled`, suppress public trace when `context.is_some()` |
| 10 | Assessment | `src/toolkits/codemode/assessment_acp.blood:215-261` | 3 named checkpoints (`loop_top`, `before_tool_call`, `before_completed`) for `StopCancelled` vs `StopStale` |
| 11 | Plan / Captain | `src/transport/plan/plan_exploration_runtime.blood:77-95` | `existing_run_id`, `close_on_exit: false`, `CodeModePolicy.Ignore`, `StopCompleted`/`StopUnavailable` |
| 12 | Plan pump loop | `src/transport/plan/plan_wire.blood:171-220` | `plan_run` (`run_is_active` + 30s timeout) migrated onto `run_agent` / shared timeout helper |
| 13 | Onboarding | `src/transport/projects/onboarding_wire.blood:863-982` | Extract `onboarding.apply_update` from `onboarding.pump_bound`; `existing_run_id`, `close_on_exit: false`, `DispatchObserver` |
| *(+)* | Pi socket loop | `src/harnesses/providers/pi/codemode_bridge.blood:385` | Folded into `pi_adapter_*` in Wave 3.5C (multiplexed non-deadlocking socket + `OnboardingRpc` preserved) |

---

## 5. Parallel Wave Execution Plan (Zero-Breakage Ordering)

```mermaid
flowchart LR
    W0["Wave 0<br/>Contracts + DAG + Observed Process"] --> W1["Wave 1 (4 parallel)<br/>1A..1D (existing seam)"]
    W1 --> W2["Wave 2 (3 parallel)<br/>Explore + 6 Verify"]
    W2 --> W3["Wave 3 (4 parallel)<br/>Worker · Specify · Assess · Plan/Onboard"]
    W3 --> W35A["Wave 3.5A<br/>ProviderToolRequest + Usage + Ledger"]
    W35A --> W35B["Wave 3.5B-D (3 parallel)<br/>Vibe · Pi · Codex MCP Relay"]
    W35B --> W40["Wave 4.0<br/>Eval Contracts"]
    W40 --> W4["Wave 4 (3 parallel)<br/>Store · Providers · Metrics"]
    W4 --> W5["Wave 5 (4 parallel)<br/>Trace · Toolkit · DAG · Judge"]
    W5 --> W60["Wave 6.0<br/>agents.blood"]
    W60 --> W6["Wave 6 (3 parallel)<br/>Runner · Core Suites · Skill Routing"]
    W6 --> W65["Wave 6.5<br/>Registry + CLI + Smoke"]
```

### Wave 0 — Contract Freeze *(Integration Owner only)*
1. Create `src/agents/runtime/{trace,spec,observer}.blood` (no `Copy` on `str`-bearing enums; includes `StopCompleted`, `StopUnavailable`, named Assessment checkpoints).
2. Add **`ProcessRuntime.Observed(program)` / `execute_process_observed(...)`** in `src/toolkits/codemode/process.blood` (`CodeModeObserver` hook capturing `tool_search`/`api()`, inner `ToolCall`/`ToolReply`, `error_kind`, `console_output`, `error_line`). **Keep existing `ProcessRuntime` / `execute_process*` signatures untouched** (providing `CodeModeObserver.Noop` internally).
3. Expose pure `pub` DAG validators in `src/missions/specify/orchestration.blood`:
   - `validate_seq_steps`, `validate_parallel_steps` (returning `Result<Map<str, Vec<str>>, str>` ancestor map), `validate_mode_coverage`.
   - **Reconcile** `preview_parallel` (`orchestration.blood:133-199`) with `lc_validate_parallel` (`leader_control.blood:343-344`) so duplicate `ContractFreeze` per `project_id` is consistently rejected.
4. Add `pub fn validate_handoffs_disjoint(...)` in `src/missions/specify/leader_control.blood`: check **prefix/directory containment** (`"src/a"` vs `"src/a/b.blood"`) restricted to pairs in the **same `project_id`** that are **incomparable in the `ancestors` map**. Also add `provider_to_leader_worker_id` (or accept `"vibe"` alongside `"mistral-vibe"`).
5. **Gate:** `blood check --all-errors` → `ok: check`. Commit.

### Wave 1 — Shared Agent Runtime on Existing Seam *(4 parallel workers)*
| Lane | Exclusive files | Deliverable |
| --- | --- | --- |
| **1A** | `src/agents/runtime/provider.blood` | `ProviderEnv` loader + per-task `ManagedProviders` helper |
| **1B** | `src/agents/runtime/runner.blood` | `run_agent` + `run_agent_tool_free` using **existing `ProviderCall`/`AcpReply`** (`ok: check` guaranteed!) |
| **1C** | `src/agents/runtime/builder.blood`, `src/agents/runtime/presets.blood` | Fluent `AgentBuilder` (`ProviderCapabilities` w/ `thinking_key`, `thinking_values`, bypasses `Catalog.ManagedVibe.validate`, fail-fast `BuildError`) + 8 role presets filtering `withheld_tools` |
| **1D** | `src/agents/runtime/trace_format.blood` | Compact span-tree formatter (`format_trace`) + `summarize_tool_errors` |

*Wave 1 Gate:* write `src/agents/runtime/__test__/runner_tests.blood` (`blood check` → `ok: check` + focused test). Commit.

### Wave 2 — Migrate Clean Loops *(3 parallel workers)*
- **2A:** `src/toolkits/subagents/dispatch.blood` (Explore subagent).
- **2B:** `src/missions/verify/{review,multi_verify}.blood` (4 Verify loops).
- **2C:** `src/missions/verify/{initial_run,follow_up_run}.blood` (2 tool-free Verify loops).
*Wave 2 Gate:* `blood check --all-errors` + focused tests one file at a time. Commit.

### Wave 3 — Migrate Complex Loops *(4 parallel workers)*
- **3A:** `src/workers/run.blood` (outer `run_graph_exchanges` untouched).
- **3B:** `src/missions/specify/run.blood`.
- **3C:** `src/toolkits/codemode/assessment_acp.blood` (3 named checkpoints).
- **3D:** `src/transport/plan/plan_exploration_runtime.blood`, `src/transport/plan/plan_wire.blood` (`plan_run`), `src/transport/projects/onboarding_wire.blood` + `src/projects/onboarding/session.blood` (extract `apply_update`).
*Wave 3 Gate:* confirm `0` duplicated `Adapter.next(` loops; rebuild `libhost_blood.so` + run `sakti-iroh-spike`. Commit.

### Wave 3.5A — Host-Safe Provider Seam & Usage *(Integration Owner)*
- Upgrade `src/agents/adapter.blood` (`ProviderToolRequest`, `ToolRequestKind.{ListTools, CallCodeMode}`, `ProviderToolReply.{Ok, ProtocolError}`, `RunUpdate.Usage` with `UsageMode.{Delta, Cumulative, ContextSnapshot}`), `src/agents/runtime/runner.blood` (sole loop caller — runs `agents.Ledger` + `ProviderCodeMode.{catalog, run}` + excludes `.Usage` from `max_frames`), `src/harnesses/providers/managed_adapter.blood`, `src/plan/turns.blood:350`, `src/projects/onboarding/session.blood:93,276-277`.
- **Provider layer signatures updated:** `Vibe` (`src/harnesses/providers/vibe/acp.blood:163`), `Pi` / `Pi.WithProgram` (`src/harnesses/providers/pi/adapter.blood:502,545`), `Codex` / `Codex.WithProgram` (`src/harnesses/providers/codex/session.blood:942,986`).
- **Fate of `src/agents/codemode_bridge.blood` (+ 17 tests in `codemode_bridge_tests.blood`):** keep `agents.Ledger` limits, `ForgedScope` unknown-key checks, and `ProviderCodeMode.{catalog, run}` dispatch intact; move raw ACP JSON-RPC framing into `vibe/acp.blood`, and migrate all 17 tests to `ProviderToolRequest` / `ProviderToolReply`.
- Keep `context_capture.blood` raw audit capture intact via `raw_frame: Option<str>`.
- Explicitly track & update fake `Adapter`/`AcpReply` `__test__/` files across `workers/`, `missions/{verify,specify}/`, `toolkits/{subagents,codemode}/`, `transport/`, `plan/`, `projects/onboarding/`, and `harnesses/providers/{vibe,pi,codex}/`.

### Wave 3.5B–D — All 3 Providers on `sakti_codemode` *(3 parallel workers)*
| Lane | Exclusive files | Deliverable |
| --- | --- | --- |
| **3.5B — Vibe** | `src/harnesses/providers/vibe/acp.blood` | Emit `ProviderToolRequest` (`ListTools` + `CallCodeMode` w/ `session_id` + `raw_frame`); enforce post-encode `262_144` B prompt cap; emit `UsageMode.ContextSnapshot` (`{used, size}`) |
| **3.5C — Pi** | `src/harnesses/providers/pi/{adapter,codemode_bridge}.blood` | Supply `tool_description`/`tool_schema_json` before spawn; multiplex short stdout reads (`15ms`) with `pi_lifecycle_poll` in **both** `start` and `next` (no deadlock!); hold pending `(client_fd, jsonrpc_id)` in `PiAdapterState`; accept `stopReason: "toolUse"` + empty answer; preserve `OnboardingRpc`/`PiPreOfferWitness`/`PiSessionBoundary`/`pi_attach_system_prompt`; wire `PiLifecycleSocket` explicitly (preserving `iroh_plan_tick`); emit `UsageMode.Delta` |
| **3.5D — Codex MCP Relay** | `src/harnesses/providers/codex/{session,client,transport}.blood` (+ relay launcher wiring matching `apps/host/src/toolkits/mcp.rs:30,51`) | (1) Send `model`, `config.model_reasoning_effort`, and `history` in `thread/start` / `turn/start`. (2) Port `codemode_config` (`mod.rs:344-359`) + `strip_model_catalog` (`codex debug models --bundled`) disabling native tools. (3) Wire **`mcp_servers.sakti`** → **`sakti-mcp-stdio`** relay (reuse existing Forge-built relay binary or a tiny Blood/C stdio relay; never direct `cargo`) → Host `0o600` Unix socket (multiplexed non-deadlocking inside `codex_adapter_*`, keeping `item/tool/call` dynamic tools denied!). (4) Parse `thread/tokenUsage/updated` as `UsageMode.Cumulative`. |

*Wave 3.5 Gate:* `blood check --all-errors` → `ok: check`; fake-peer `ListTools` + `CallCodeMode` (`sakti_codemode`) + `Usage` roundtrips pass for **`vibe`, `pi`, AND `codex`**; rebuild `libhost_blood.so` + run `sakti-iroh-spike`. **Guaranteed milestone: `sakti_codemode` works with Codex!** Commit.

### Wave 4.0 — Eval Contract Freeze *(Integration Owner)*
Create `src/evals/types.blood` (`UnitScore`, `EvalTarget` holding `AgentBuilder`, `{seq, dag, max}` modeled as `Case`s, pure-data `Gate`/`Scorer`, `Suite`, `Grade`, `Verdict`, `GradeCtx`, replay-of-replay `source_run_id` join contract) and `src/evals/services.blood`. Gate: `ok: check`. Commit.

### Wave 4 — Eval SDK Core & Storage *(3 parallel workers)*
- **4A (`src/evals/store.blood`):** `sql.sqlite` schema (Section 3.2), `std.compress.zstd.{compress, decompress}` (`max_out = 16 MiB`), `sql.tx_retry_write` returning `Result<T, sql.Error>`.
- **4B (`src/evals/providers.blood`):** `FromSqlite`, `ToolMockExec.Static` (`ToolDispatcher` under real `ProcessRuntime.Observed` + `agents.Granted`), `Judge.Noop`, **`Judge.Agent(spec)`** (all 6 D6 safety layers).
- **4C (`src/evals/metrics.blood`):** unbiased `pass@k`, `pass^k`, `schema_error_rate`, `std.f64.is_finite`, `diff_runs` walking replay `source_run_id` chains + drift warnings (`judge_thinking`, `tool_catalog_hash`, `skill_bundle_hash`, `policy_hash`, `git_dirty`).
*Wave 4 Gate:* `src/evals/__test__/store_and_metrics_tests.blood` (including double-escape truncation, fenced-JSON with backticks in `reason`, replay-of-replay `diff`). Commit.

### Wave 5 — Graders *(4 parallel workers)*
- **5A (`src/evals/graders/trace.blood`):** Tier 1 deterministic gates with exact `evidence_seqs`.
- **5B (`src/evals/graders/toolkit.blood`):** `ToolCallAccuracy`, `TrajectoryAccuracy`, `SchemaErrorRate`, `TurnsEfficiency` consuming `CodeModeObserver` events.
- **5C (`src/evals/graders/dag.blood`):** calls Wave 0 reconciled `pub` validators + `validate_handoffs_disjoint` + antichain/critical-path metrics + `"vibe"` ↔ `"mistral-vibe"` mapping.
- **5D (`src/evals/graders/judge.blood`):** `SkillJudge` + `RubricJudge` (nonce-delimited JSON-escaped transcript, never coerces `.Unknown` to `.Pass`).
*Wave 5 Gate:* synthetic-trace unit tests in `src/evals/graders/__test__/`. Commit.

### Wave 6.0 — Default Agent Definitions *(Integration Owner)*
Create `src/evals/definitions/agents.blood` using `AgentBuilder` across `vibe`, `pi`, and `codex` (all Code Mode-enabled after Wave 3.5!).

### Wave 6 — Runner & Core Suites *(3 parallel workers)*
- **6A (`src/evals/runner.blood`):** `std.tasks.for_n_bounded` returning pure `Portable` `Result<TrialOutcome, EvalError>` (NO `sql.sqlite.Open`/`EvalStore`/`Judge` inside parallel closure; `--concurrency >= 1`), batch-flushing to shared `sql.sqlite.Open` after completion, CLI override resolver (D7).
- **6B (`src/evals/suites/{toolkit_api,specify_dag_modes}.blood`):** positive + negative cases for toolkit `api()` (including `edit` tool) and `{seq, dag, max}` `Case`s.
- **6C (`src/evals/suites/skill_routing.blood`):** positive trigger + negative anti-overtrigger cases.

### Wave 6.5 — Registry & CLI *(Integration Owner)*
Create `src/evals/suites/registry.blood` and `src/evals/cli/main.blood` (explicitly `provide` `std.os.Libc`, `std.tasks.PoolTasks`, `PiLifecycleSocket`; `std.os.args()[0]` is first user arg; graceful non-git fallback). Run 1-case smoke eval on `vibe`/`pi`/`codex` + `$0` replay + `diff`. Commit.

### Wave 7 — Deferred / Post-v1
- Linear `WorktreeHandle` + `Workspace.Live` + external `verify.sh` + `reference.patch`.
- New `claude` / `opencode` provider adapters.
- `human_labels` judge calibration table.
- Full multi-agent `OrchestrationBuilder` (`Solo` vs `Orchestration`).
- Optional workspace extraction to `apps/sakti-eval/`.

---

## 6. CLI Usage Examples

```sh
# 1. Single edit-tool eval on Vibe, overriding model without editing code
blood run host_blood.evals.cli.main -- run \
  --suite toolkit_api --case edit_tool \
  --provider vibe --model devstral-2 \
  --trials 3 --no-judge --tag edit-vibe

# 2. Same case on Codex (full sakti_codemode via Wave 3.5D MCP relay!)
blood run host_blood.evals.cli.main -- run \
  --suite toolkit_api --case edit_tool \
  --provider codex --model gpt-5-codex --thinking medium \
  --judge-provider vibe --judge-model devstral-2 \
  --trials 3 --tag edit-codex

# 3. Same case on Pi
blood run host_blood.evals.cli.main -- run \
  --suite toolkit_api --case edit_tool \
  --provider pi --model anthropic/claude-sonnet-4-6 --thinking medium \
  --trials 3 --tag edit-pi

# 4. Specify Leader DAG modes (seq / dag / max are Cases) across targets
blood run host_blood.evals.cli.main -- run \
  --suite specify_dag_modes --trials 3 --concurrency 4 --tag dag-v1

# 5. $0 replay + diff (walks source_run_id chains automatically)
blood run host_blood.evals.cli.main -- replay \
  --suite toolkit_api --from edit-codex --tiers trace,toolkit --tag edit-codex-v2
blood run host_blood.evals.cli.main -- diff edit-vibe edit-codex-v2
blood run host_blood.evals.cli.main -- inspect <trial_id>
```

---

## 7. OpenCode DeepSeek Worker Brief Template

```markdown
# Worker Brief — <Wave/Lane Name>

> **Mandatory startup:**
> 1. Load `/home/eekrain/CODE/sakti-blood-rewrite/.agents/skills/blood/SKILL.md`.
> 2. On hangs or dependency errors after `ok: check`, load `.agents/skills/blood-troubleshoot/SKILL.md`.
> 3. Do NOT explore unrelated files. Start editing your assigned files immediately.

## Assigned files (edit ONLY these)
- `apps/host-blood/src/...`

## Do NOT edit
- `package.blood`, `package.lock`, `migrations/`, `src/db/`, or any file outside your list.
- Do NOT run `cargo`, `forge`, full runtime test suites, multi-directory `blood test`, or `for` loops.

## Blood 0.0.25 traps (do not repeat)
- `str` is NOT `Copy` — never put `@derive(Copy, ...)` on types holding `str`.
- Default layers only auto-wire at top-level `main()`, never in helpers/tests/`@export`.
- `std.tasks.for_n_bounded` closures run under `BodyAmbient.Parallel`: cannot `fails`, cannot capture non-`shareable` services (`sql.sqlite.Open`, `EvalStore`, `Judge`), must return `Portable` `Result`, and require `max_concurrency > 0`.
- `sql.tx_retry_write(attempts, |mut tx| -> Result<T, sql.Error>)` requires returning `Result` via `try { ... }`.
- Use `sql` + `sql.sqlite` (NEVER `bsqlite`). Lock trace compression to `std.compress.zstd` (`max_out = 16 MiB`).
- Never interpolate `get_view(i)` / `view_of()` in `sql"..."` — use `get_cloned(i)`.
- Never put `${sql.frag(...)}` inside a plain `"..."` string.
- Guard `f64` with `std.f64.is_finite`. Use `std.r#test.TempDir` only in tests; in CLI use `std.Uuid.v4()` + `create_dir_mode(0o700)` + `defer remove_tree`.
- `std.os.args()[0]` is the first user argument, not `argv[0]`.

## Compiler check loop (in your isolated worktree)
1. `cd apps/host-blood && nix develop ../.. -c blood check --all-errors` → fix until `ok: check`.
2. **Only after `ok: check`**, run one single-file probe if a test file exists:
   `cd apps/host-blood && time timeout 90 nix develop ../.. -c blood test <one-test-file> --list`
   (Skip `--list` and hand off immediately if only cross-lane errors remain. Never bump `timeout`.)

## Handoff format
- Changed files list
- Exact `blood check --all-errors` output
- Exact `--list` output (or reason skipped)
- Any cross-lane blockers spotted
```

---

## 8. Locked Decisions Summary

| ID | Topic | Locked Choice (v3) |
| --- | --- | --- |
| **D1** | Package layout | `apps/host-blood/src/evals/` for v1 (clean extraction contract for later `apps/sakti-eval/`) |
| **D2** | Sequencing & seam | Migrate all **13** loops first on existing seam (Waves 0–3); then upgrade to Host-safe `ProviderToolRequest`/`ProviderToolReply` + `agents.Ledger` across `vibe`, `pi`, and **Codex MCP relay** (Wave 3.5) |
| **D3** | Agent Builder | Fluent `AgentBuilder` + `ProviderCapabilities` (`thinking_key`, `thinking_values`, `"vibe"` ↔ `"mistral-vibe"`), fail-fast `BuildError` |
| **D4** | Usage telemetry | `RunUpdate.Usage` with `UsageMode.{Delta, Cumulative, ContextSnapshot}` (excluded from `max_frames`) |
| **D5** | All 13 loops | Includes `plan_wire.blood:171-220` (`plan_run`), `StopCompleted`/`StopUnavailable`, 3 named Assessment checkpoints, `onboarding.apply_update` |
| **D6** | Judge execution | `Judge.Agent(spec)` (no `curl`/TLS) with 6-layer safety, post-encode `262_144` B cap, line-anchored fenced-JSON → `.Unknown` |
| **D7** | CLI overrides | `--provider`, `--model`, `--thinking`, `--judge-provider`, `--judge-model`, `--judge-thinking`; replay-of-replay `source_run_id` tracking |
| **D8** | Blood `0.0.25` rules | No `Copy` on `str`, `ProcessRuntime.Observed`, `for_n_bounded` batch flush, `zstd` (`16 MiB` cap), `sql.tx_retry_write`, `blood run` |
