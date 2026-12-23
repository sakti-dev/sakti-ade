# Explore provider selection, tool results, and chat activity

## 1. What broke

The observed Captain turn started an Explore child on Codex with `gpt-6.2-sol`. The child finished in about 19 seconds. Its five Code Mode scripts produced six tool calls, including successful `ls` and `grep` results. The Host sent the results as MCP `content` and sent a receipt as `structuredContent`. Codex's default result selection takes the structured payload when both are present. That explains the child seeing receipts in place of repository content and Captain seeing a receipt in place of the child's reply.

The Host journal also contains Explore's script events, tool events, text and terminal status. It groups them by attempt ID under the child run's conversation ID. The Client subscribes to the right conversation, then looks up the events using the run ID as the turn ID. The missing activity is a separate defect from the missing model-visible output.

References

- [Code Mode result assembly](../../apps/host/src/toolkits/codemode/port.rs#L253) and [MCP response write and trace](../../apps/host/src/toolkits/mcp.rs#L472)
- [Child stream identity](../../apps/host/src/toolkits/subagents/continuity.rs#L767) and [Explore transcript](../../apps/client/src/domains/chat/components/ExploreRunTabs.tsx#L122)
- [Provider catalog and validation](../../apps/host/src/agents/mod.rs#L177) and [child admission](../../apps/host/src/toolkits/subagents.rs#L687)

## 2. Agreed tool interface

Use **provider**, matching Settings → Providers. The provider ID identifies the Sakti integration. For example, `pi` selects Pi and a model ID returned by Pi may include a prefix such as `kei/`. Existing Rust and wire types can keep `AgentSelection.configuration.agent_id`.

```js
return text(await provider.list({}));
```

```js
return text(await subagent.run({
  preset: "explore",
  provider: "pi",
  model: "<exact model ID returned by provider.list()>",
  projects: [projectId],
  title: "Trace Host execution",
  task: "Trace how Captain, Build, and Verify enter the Host harness."
}));
```

The proposed catalog result has a `providers` array with a stable `id`, a display `name`, and `models` containing exact `id` and display `name`. It lists only providers and models selectable for a subagent in the caller's scope. Follow the returned next_offset with provider.list when a page has more models. An empty catalog is a successful empty list. A catalog read failure is reported as an error.

- Omitting both fields inherits the parent's resolved selection, including supported options. Revalidate it for the child role.
- Providing an explicit selection requires both fields. The exact model ID comes from the chosen provider. Resolve fresh options for explicit selection through existing agent validation and defaults. A parent's effort, profile, or provider-specific options do not carry over to an explicit selection.
- Reject unknown, disabled, unavailable, and role-incompatible providers. Reject unknown, hidden from selection, and unsupported models. Include custom models only where the provider supports them and accepts the configured ID for this role. Follow existing model preferences and role-specific guidance for provider defaults.
- Return a bounded, model-readable error identifying the rejected field and whether refreshing `provider.list()` would help. Use stable reason codes for disabled provider, unavailable provider, invalid model, and catalog failure. There is no silent fallback.
- Expose the catalog via Code Mode to roles that can spawn subagents. Explore and General share selection and admission rules. Keep current capabilities, project mounts, read-only rules, and nested-subagent limits.

## 3. Phased implementation

### Phase 1. Restore model-visible Code Mode results

1. Reproduce the Codex failure with the recorded MCP response shape and the default preference for structured results. Include small sentinel outputs for a file listing and a child report.
2. At the model-facing response adapter, put execution status and the formatted tool output into one authoritative MCP text result for Codex. Preserve the receipt independently for Sakti's journal, UI, overflow lookup, and raw context correlation. Audit internal consumers of `structuredContent` before changing the adapter and keep Pi and Vibe behavior covered. Keep separate tracking for tool transport errors and script outcomes.
3. Confirm child output survives both hops. The child must see its own tool results and Captain must see the completed child reply. Preserve existing output caps, truncation notices, overflow accessibility, and redaction policy.

### Phase 2. Repair the shared Explore transcript

1. Keep the tab and subscription keyed by run ID. Project the chat stream by actual attempt IDs in the run's conversation. Reuse the shared transcript and activity rendering. Render the assignment once and each attempt's activity in order. Use the stored reply as a fallback for older histories without frames and prevent duplicate replies when frames arrive.
2. Resolve live and terminal state from the current attempt and durable run status. Keep the parent row and child tab consistent after completion, interruption, or a safe successor. Do not merge two children or two attempts into one timeline.
3. Surface the actual resolved provider and model on the shared transcript for new runs. Use the durable assignment selection in the authenticated projection and live events. Older records without selection show no invented model. Replace the current read-only picker label that reads from general picker state.
4. Retain the existing completion meaning. A finished provider turn can report that its task was incomplete. Display the reply as delivered. Tool failures, provider errors, and interruptions should have distinct visible outcomes. Structured verification of findings is outside this change.

### Phase 3. Add provider discovery and validated selection

1. Extend the Host-owned agent catalog and selection validation for the child execution role. Use the same persisted enablement and model settings as Providers. Keep discovery read-only and scoped to the current Host. Avoid starting providers or probing accounts from a tool call. Return only catalog fields needed for selection, with bounded output.
2. Extend the Code Mode declaration, schema, dispatcher, and tool guide for `provider.list()` and the paired input fields. Include a short example using exact IDs and explain inheritance. Keep declarations and actual dispatch in sync for Captain, Onboarding, and eligible Leader phases.
3. Resolve and validate selection before child admission writes any rows or invokes an adapter. Recheck enablement at dispatch using current settings and settle a structured failure if the provider was disabled after admission. Treat discovery as a snapshot. Keep existing ownership, cancellation, and replay protections. Recovery uses the originally stored selection and fails if it is no longer executable.
4. Audit continuity checks for places where parent and child currently share a selection. Authenticate the parent using the parent's original selection and authorize the child using its frozen resolved selection. Bind child replay and continuation to that child selection. A distinct child provider must neither reject a valid parent fence nor weaken it.

Phase 1 and the transcript identity work in Phase 2 can proceed in parallel. Phase 3 can proceed alongside them after the tool interface is agreed. The shared selection display depends on the Phase 3 wire projection. Land the end-to-end verification after integration.

## 4. Regression suite

| Surface | Required cases |
| --- | --- |
| Model-facing MCP response | Codex sees a unique sentinel from `ls`, `read` with hashlines, and a multi-value `return text(...)`. Test structured-object output, a thrown script error, empty output, truncation, and overflow. Verify that receipt fields and raw context correlation survive the adapter change without leaking private fields. Check Pi and Vibe mock adapters still receive readable output. |
| Parent → child → parent | Fake provider starts a Captain turn, spawns Explore, reads a fixture file, and returns a unique finding. Assert the child sees the fixture content, Captain sees the finding, the Host persists both results, and each invocation happens once. Cover General through the same contract. Include a deterministic Codex-style consumer that prefers structured results so the original regression fails before the fix. |
| Stream identity and replay | Journal and snapshot contain the same child conversation ID with a different turn ID. Cover live tool start and result, text deltas, terminal event, snapshot-only reopen, disconnect and replay, duplicate frames, multiple children, and a successor attempt. Verify legacy fallback, failed and interrupted children, and that late frames cannot overwrite a successor's outcome. |
| Shared Client transcript | Mount Explore from Captain and a Mission chat. Assert the assignment, tool accordion, its output, Markdown reply, actual provider/model label, and terminal state. Verify open while running, open after completion, and close/reopen. Use the real wire identity shape in fixtures. |
| Provider discovery | Enabled and ready providers list exact model IDs. Disabled, unavailable, authentication-required, and role-incompatible providers are excluded. Verify model preferences, supported custom models, same model ID on two providers, empty catalogs, read failures, bounded results, and zero disclosure of credentials or config paths. |
| Child admission | Omitted pair inherits. Valid explicit pair can differ from the parent. Reject provider-only, model-only, malformed or unknown IDs, disabled provider, model from another provider, unsupported options, and invalid child scope. Rejected calls leave no child assignment or adapter invocation. |
| Races, replay, and recovery | Disable a listed provider before calling `subagent.run` and between admission and dispatch. Check cancellation while resolving a provider. Concurrent replays create at most one matching child and never change the stored selection. An explicit model change is distinguishable from an identical replay. Recover on the frozen provider/model and fail clearly when disabled. Verify an invalid or replaced parent cannot admit or settle a child. |
| Tool catalog and prompt conformance | `api()` advertises the actual names, argument types, and guide examples. Verify `provider.list()` and `subagent.run()` availability and dispatch for eligible phases. Assert excluded roles cannot call them by bypassing discovery. |

Extend existing suites where practical, particularly `codemode_captain_verify_subagents`, `subagent_workspace_continuity`, `codemode_codex_continuity`, `raw_runtime_context`, `agents_service`, and the shared Client chat tests. Use injected provider fixtures and an isolated Reylo-backed database. Routine regressions must run without live credentials.

## 5. Acceptance and verification

1. Run focused Host suites through Forge in the pinned Nix environment with limited concurrency. Run Host formatting and strict Clippy on affected targets. Verify the Client with `nsh check apps/client` and `nsh test apps/client`.
2. In the native Client, start Explore from Captain with default inheritance, then run it with an explicit provider and discovered model. Verify the live tool rows, reopened transcript, actual model badge, and a finding in Captain's response.
3. Disable the chosen provider and repeat the same call. Confirm the error is visible and no new child starts. Repeat the original Codex case and verify that both child tool output and the child's report reach their recipient.
4. Run the broader Host and Client checks in CI. Record any live provider checks separately from deterministic regression results.
