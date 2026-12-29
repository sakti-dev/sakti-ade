# Wave 2C — Agents core complexity refactor

Read [README.md](README.md) first. Do **not** start until Wave 1 is integrated.

## Owned Paths

- `apps/host-blood/src/agents/codemode_bridge.blood`
- `apps/host-blood/src/agents/catalog.blood`
- `apps/host-blood/src/agents/preferences.blood`

## Targets (extract cohesive `priv fn` helpers; zero behavior change)

1. `answer_tool_request` (complexity **55**) — split request validation, `ListTools` reply building, and `CallCodeMode` dispatch/reply framing.
2. `validate_catalog_configuration` (complexity **50**) — split length checks, token checks, model membership, and option allowlist checks.
3. `preferences_update` (complexity **44**) — split action validation, receipt check, and DB mutation helpers.

## Verification

- `cd apps/host-blood && nix develop ../.. -c blood check --all-errors` → `ok: check`
- `/home/eekrain/.local/bin/bandage complexity apps/host-blood/src/agents` → confirm target functions are `< 25` (or sharply reduced).
- `git diff --check` → clean.
