# Wave 2B — Pi complexity refactor

Read [README.md](README.md) first. Do **not** start until Wave 1 is integrated.

## Owned Paths

- `apps/host-blood/src/agents/providers/pi/adapter.blood`
- `apps/host-blood/src/agents/providers/pi/codemode_bridge.blood`

## Targets (extract cohesive `priv fn` helpers; zero behavior change)

1. `pi_adapter_next` (complexity **156**) — split into helpers for: lifecycle socket poll/staging, stdout event dispatch (`message_update`, `tool_execution_*`, `agent_end`, usage deltas), and terminal state/error mapping.
2. `pi_run_codemode_session` (complexity **64**) — extract setup/event-pump helpers while preserving `PiPreOfferWitness`, `PiSessionBoundary`, and socket cleanup ordering verbatim.

## Verification

- `cd apps/host-blood && nix develop ../.. -c blood check --all-errors` → `ok: check`
- `/home/eekrain/.local/bin/bandage complexity apps/host-blood/src/agents/providers/pi` → confirm target functions are `< 25` (or sharply reduced).
- `git diff --check` → clean.
