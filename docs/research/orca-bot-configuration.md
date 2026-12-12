# Orca bots compared with Sakti profiles

Source: local `/tmp/orca` at commit `55eeac3e74dff58534de81cd3f2008121338d43a`.
Source-only investigation; no Orca application was run. This is a bounded review,
not a complete account of Bot lifecycle or storage. The delegated researcher did
not save its requested report; this note captures the parent-verified findings.

## Verified findings

- A Bot is a named, stable identity, not simply a model preset. Its schema includes
  an ID, name, execution host, home folder/workspace, agent runtime, optional
  permission override and launch configuration, plus members and connector fields.
  See `/tmp/orca/src/shared/bots/bot-record-schemas.ts:153` (BotSchema onward).
- Model and options live under the optional `launch` value. The launch helper
  converts them into new-chat seed options and filters unsupported options when
  selections change. Permission mode is stripped from these seed options, rather
  than treated as an ordinary model option.
  See `/tmp/orca/src/shared/bots/bot-launch.ts:33` (botLaunchSeedOptions) and
  `:96` onward (botLaunchWithPicks; line positions may vary across checkouts).
- Background startup deliberately distinguishes explicit defaults from the model
  remembered from the owner's last interactive chat. The Bot's own launch wins;
  absent its own model, background startup uses an explicit agent default, then
  the agent default. See `/tmp/orca/src/main/bots/bot-start-options.ts:12`–`:34`.
- Bot mention tokens bind to IDs, not only visible names. They can address a Bot,
  a specific Bot chat, or a Bot on a paired computer. See
  `/tmp/orca/src/shared/bots/bot-mention-context.ts:1`–`:62`.
- The session-mention integration reads the mentioned Bot's `SOUL.md`, resolves
  selected chat identity, and constructs contextual instructions. This path by
  itself does **not** prove automatic fan-out or immediate execution of every
  mentioned Bot. See `/tmp/orca/src/main/bots/bot-session-mentions.ts:17`–`:33`
  and `:79` onward (token resolution and home-file read).

## What this means for Sakti

Orca's Bot is closer to a reusable configured agent/persona than Sakti's old
phase-to-model mapping. Keep distinct concepts:

1. Reusable agent configuration: name, runtime/provider, model, options and
   optional instructions/capability limits.
2. Session/attempt: one actual execution using a snapshot of that configuration.
3. Assignment: the Leader chooses an agent configuration for a Work Slice.
4. Mention: the user explicitly identifies an agent or collaborator; its actual
   execution/routing semantics still need a separate Sakti decision.

Adopt stable IDs behind mention labels and explicit configuration precedence.
Do not infer that the last chat model is the intended background default.
Sakti need not adopt connectors, automations, sharing, paired Bot mailboxes or
persistent Bot homes just to support reusable task configurations.

User-pinned defaults and frequency-based suggestions are separate. Count explicit
user picks as preference evidence, not automatic Leader choices; otherwise the
ranking reinforces its own earlier decisions. Learned suggestions must not
silently override an explicit default or expand execution permissions.

## Limits

The exact Bot record persistence writer, whole lifecycle, task assignment policy,
and any learned ranking are not established by these source excerpts. No claim
of global absence is made. Do not copy the delegated report's general TUI auto-pick
order into Bot configuration: those are different selection paths.
