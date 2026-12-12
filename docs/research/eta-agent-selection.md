# Research: ETA agent-selection semantics (@Antigravity @Codex @Claude … vs Sakti Leader per Work Slice)

Pinned ETA commit: `1be21343e410d8c31a8f2e952d644e2e1670ad34`.
Remote: `https://github.com/0xfe-project/eta.git` → permalinks use `https://github.com/0xfe-project/eta/blob/1be21343e410d8c31a8f2e952d644e2e1670ad34/<path>`.

Search scope: bounded. Greps over the ETA checkout (`/tmp/eta.boAw0J`) only; no codedb/graph MCP tools available in this session (searchTools returned no matches), so navigation was targeted `rg`/`grep`. Sakti-side check for settings/favorites/status.ts was mostly inconclusive (path `apps/client/src/pages/settings/runtimes/status.ts` does not exist in the Sakti checkout; no `favorite`/usage-scoring code found in the searched Sakti paths).

## 1. Mention parsing

- `packages/client-contracts/src/composer-target.ts:21-30` (`escaped`, `written`): a mention is `@label` where label is preceded by start/whitespace/Chinese punctuation and followed by whitespace/punctuation/end. Equal display names are disambiguated via `mentionLabel` (`composer-target.ts:34-39`) — duplicates become `name·<id-prefix>` (id prefix only, not the id).
- `packages/client-contracts/src/composer-target.ts:41-55` (`mentionedMembers`): resolves explicit mentions in written order (earliest `@` wins per member); special aliases `所有人` / `everyone`.
- The same parser logic is duplicated in `apps/tui/src/ext/conversation/model/mentions.ts` (same `written`/`mentionedMembers`).

## 2. Multiple @mentions: all named members are recipients, not a new task assignment

- `packages/client-contracts/src/routing.ts:33-47` (`routeUserMessage`): `named = [...new Set(mentions)].filter(in members)`; if any named, `targets = named`, `named = named`. So **every mentioned member is a target**; there is no "first mention wins" rule and no auto-spawn of unmentioned agents.
- `packages/client-contracts/src/routing.ts:58-64` (`heldFor`): a message is "held" only when *every* target is busy; with multiple targets some idle is enough.
- Host side: `apps/eta/src/conversations/engine.ts:729-737` calls the policy's `route({members, mentions, steward})`; `packages/client-contracts/src/routing.ts:21-31` (`namedMembers`) deduplicates; message is recorded with `mentions: routing.named` (`engine.ts:773`).
- The wake budget caps subsequent **agent-to-agent** mentions caused by a user message, not the number of the user's initial recipients: `apps/eta/src/conversations/routing.ts:12-30` (`WAKE_BUDGET = 5`, `judgeMention`: the fifth agent mention still wakes with a reminder; beyond that agent mentions become context only until the user speaks again).

Task-level analog: `apps/eta/src/tasks/board.ts:988-1018` (`routeComment`): a comment "mentions agents: it goes to each of them, and to the executor only if it is one of them." Comments on tasks are routed to each mentioned agent in its own run of its own (`apps/eta/src/tasks/tasks.ts:1009-1011` comment: "Each that is not the executor is woken in a run of its own on the task").

Distinct from providers vs named agents vs models:
- `@Antigravity`, `@Codex`, `@Claude` in text are **named agents** (runtime members, matched by display name/id, see `resolveNamed` in `apps/eta/src/conversations/routing.ts:38+`). A runtime name alone (without `@`) is a provider/selection concept; agent names come from the host member list (`useAgentMentions`, `apps/client/src/services/agent-mentions.ts:1-17` maps host.agents() to mentionable labels).

## 3. Sakti Leader / Work Slice comparison

No "Work Slice" or Leader-selection code found in the searched Sakti paths (greps returned nothing for `Work Slice|WorkSlice`). No frequency-based learned preference or scoring found in ETA either (only `low-frequency liveness` in `packages/client-contracts/src/link.ts:266` — unrelated).

Negative findings (uncertainty): search was bounded; I did not exhaustively enumerate Sakti's settings model/favorites, and did not search for "favorite"/"usage scoring" beyond the Sakti `apps/client/src` paths listed above. The known area `apps/client/src/pages/settings/runtimes/status.ts` does not exist in this Sakti checkout.

## 4. Default model

`apps/eta/src/model-backfill.ts:1-35` is a **historical migration helper**, not evidence of current runtime selection. It recovers the old config's `defaultModel` or first provider model for migration 0050; its comment explicitly says the Host dropped default models. Current model-selection policy and preference persistence remain unverified by this bounded report.

## Verified source links

- [Mention labels and resolution](https://github.com/0xfe-project/eta/blob/1be21343e410d8c31a8f2e952d644e2e1670ad34/packages/client-contracts/src/composer-target.ts#L34-L55).
- [Group recipient routing and Captain-specific routing](https://github.com/0xfe-project/eta/blob/1be21343e410d8c31a8f2e952d644e2e1670ad34/packages/client-contracts/src/routing.ts#L33-L59). Group semantics must not be generalized to Captain's single-agent conversation.
- [Agent-to-agent wake budget](https://github.com/0xfe-project/eta/blob/1be21343e410d8c31a8f2e952d644e2e1670ad34/apps/eta/src/conversations/routing.ts#L1-L30).
- [Mention menu uses registered agent identities](https://github.com/0xfe-project/eta/blob/1be21343e410d8c31a8f2e952d644e2e1670ad34/apps/client/src/services/agent-mentions.ts#L6-L18).
- [Historical model backfill](https://github.com/0xfe-project/eta/blob/1be21343e410d8c31a8f2e952d644e2e1670ad34/apps/eta/src/model-backfill.ts#L1-L35).

## 5. Recommendations (from task brief)

1. Explicit user choice priority: multiple @mentions designate *all* named agents as targets (wake set), not a single pick.
2. Leader per-task selection is a separate Sakti design decision; this bounded routing investigation does not establish ETA's complete task-assignment behavior.
3. Saved preferences / frequency scoring: no evidence of learned preference or usage-based scoring in the searched ETA/Sakti code; absent evidence ≠ absence. Do not count auto-assignment (steward fallback, single-member fallback, task executor default) as evidence of user preference.
