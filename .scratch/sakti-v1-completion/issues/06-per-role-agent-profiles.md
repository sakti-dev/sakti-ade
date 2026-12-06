---
id: 06-per-role-agent-profiles
label: wayfinder:grilling
status: closed
blocked_by:
  - 03-live-turn-control-and-acp-config
  - 05-antigravity-agy-harness-adapter
---

# Per-Role Agent Profile Configuration

## Question

Informed by [Live Turn Controls, ACP Config Options, and Resume All](03-live-turn-control-and-acp-config.md) and [Antigravity (`agy`) Adapter & Multi-Harness Switching](05-antigravity-agy-harness-adapter.md): how should named **Profiles** (e.g. `Balanced`, `Deep`, `Fast`, or custom user presets) define default `(harness, model, thinking)` across **Plan**, **Specify**, **Build**, and **Adversarial Review** roles; how are real model/thinking choices discovered and validated in Settings; how do Profile defaults interact with **Workspace**-level live composer overrides; and where do Profile settings live in the UI and SQLite?

## Resolution

### 1. 4-Role Profile Schema (`plan`, `specify`, `build`, `review`) & Phase Handoff

- Replace static `DEFAULT_PROFILES` (`"Gemini 4"`, `"Opus 4"`) with SQLite-persisted named **Profiles** configuring `(harnessId, modelId, thinkingLevel)` across 4 roles (`specify` defaults to inheriting `plan` when unset):
  - **`plan`**: Project's pinned **Plan** workspace.
  - **`specify`**: Mission **`Todo` (`specify`)** phase (high-reasoning model for `grill-with-docs` alignment).
  - **`build`**: Mission **`In Progress` (`build`)** execution and conflict-fix turns.
  - **`review`**: Fresh zero-history **`adversarial review`** session.
- **On `Approve to Build` (`specify` → `build`)** (unless the workspace explicitly overrode its config):
  - Same harness, different model/thinking → updates live via ACP `session/set_config_option`.
  - Different harness → cleanly tears down the `specify` ACP subprocess and launches the `build` harness via `session/new` seeded with `specSummary` + `buildHandoffSummary`.

### 2. Live Discovered Model & Thinking Catalog

- `@sakti-code/server` caches each harness's live `configOptions` (`model` + `thinking`/`thought_level`) in SQLite whenever sessions open, and exposes `POST /harnesses/:id/discover` (**Refresh Models**) running a fast `initialize` + ephemeral `session/new` probe and closing immediately.
- Settings Profile selectors populate from this real discovered catalog and fall back cleanly to `"Harness default"` prior to first discovery.

### 3. Local Override Precedence

- Global Profile changes apply to new **Plan** / **Mission** / **Review** sessions and workspaces still tracking the active Profile.
- Manual overrides—either **Plan** passing `harnessId` to `create_mission(...)` or the user changing Harness/Model/Thinking in the composer—persist on that **Workspace** (`overridesProfile: true`) and survive global Profile switches (with an optional `"Reset to Profile default"` action).

### 4. Dedicated Settings Page (`#/settings`)

- Clicking the top-right **Settings** gear button navigates via `@solidjs/router` (`hashHistory`) to a full Settings page (`#/settings`, with `← Back to Workspace` / `Esc`) containing **General** (Theme, Memory Mode with `Observational Memory` marked `Soon`), **Profiles** (preset CRUD + 4-role matrix), and **Harnesses** (`vibe-acp` & `antigravity` status/auth check, binary path override, and **Refresh Models**).
- Keep a compact Profile + live **Harness · Model · Thinking** switcher directly in the chat composer.
