# Wave 2A — Codex complexity refactor

Read [README.md](README.md) first. Do **not** start until Wave 1 is integrated.

## Owned Paths

- `apps/host-blood/src/agents/providers/codex/session.blood`
- `apps/host-blood/src/agents/providers/codex/plan.blood`

## Targets (extract cohesive `priv fn` helpers; zero behavior change)

1. `codex_adapter_next` (complexity **151**) — split into helpers for: socket/MCP poll step, JSON-RPC notice classification (`item/agentMessage/delta`, `thread/tokenUsage/updated`, `turn/completed`, auth/error mapping), and policy enforcement.
2. `cdx_sess_await_reply_mcp` (complexity **66**) — share reply-loop helpers with `cdx_sess_await_reply` (38) where identical.
3. `codex_idle_notice_ok` (complexity **60**) — extract per-item-type predicate helpers.
4. `codex_rollout_continuity_valid` (complexity **53**) — flatten validation guards with early returns.

## Verification

- `cd apps/host-blood && nix develop ../.. -c blood check --all-errors` → `ok: check`
- `/home/eekrain/.local/bin/bandage complexity apps/host-blood/src/agents/providers/codex` → confirm target functions are `< 25` (or sharply reduced).
- `git diff --check` → clean.
