# Code Mode environment, tool discovery, and saved output

Agents should know where a command will run, discover a callable tool without guessing its arguments, return useful results without formatting code, and search an expensive command's output without running the command again.

## Implementation handoff

This file is the implementation contract. It records the agreed behavior, the intended order of work, and what must be demonstrated at the model boundary. The work described here is planned. Existing chat formatting and raw capture are the starting point.

1. Ship the worktree context and `cwd`-only Bash together. An agent should never see the new input shape before it can see the right working directory.
2. Make `text()` variadic and add readable tool results with anchored reads.
3. Persist Bash output and add the `id` and `pipe` inputs once saved logs can be reopened safely.
4. Tighten discovery and conditional instruction updates, then verify the combined behavior across runtime adapters.

The Bash call remains `bash` throughout. Sakti continues using `sakti_codemode`, bare workspace bindings such as `read(...)`, grouped bindings such as `codedb.context(...)`, and `api()`. This work borrows OpenCode's environment instructions, catalog updates, and explicit callable paths. Scratch space, a persistent REPL, background scripts, automatic final-expression return, and timestamped conversation history are outside this implementation.

[OpenCode source audit](../research/opencode-code-mode.md) · [Sakti prompt conformance plan](codemode-prompt-and-dispatch-conformance.md) · [Runtime continuity plan](runtime-session-continuity.md)

## Agreed behavior

- `return text(...values)` accepts raw tool results, strings, numbers, booleans, lists, objects, and null together. Sakti formats them in order as one bounded, model-readable response. Tool calls continue returning data that scripts can use for branching, composition, and explicit structured returns.
- A default `read` shows one anchored file view to the model when the Host supplied anchors. Preserve the exact file tag and numbered lines. The chat accordion shows the plain file content. An explicit `format: "raw"` request shows plain text to the model as well.
- Prefer `hashline_edit` when anchors are available. If it is difficult to apply, OpenAI models may prefer `apply_patch` and other models may prefer `edit`. Use a focused raw reread for either fallback when exact source text is needed. Leave line numbers and the anchor header out of patch context and exact replacement text.
- Keep one Bash tool. `bash({ command, cwd?, pipe?, timeout_ms? })` runs a command and saves its combined stdout and stderr before an optional pipe reads it. `bash({ id, pipe? })` reads that saved log, optionally through another pipe. With no pipe, the Host returns a bounded excerpt. Each call supplies exactly one of `command` and `id`.
- Use `cwd` as Bash's only worktree selector. With one granted worktree, the default is its root and a relative `cwd` selects a directory inside it. When there are several, the Host supplies copyable working directories such as `/workspace/desktop` and resolves them against the current grant. If the Host has no default, an omitted or ambiguous `cwd` returns the allowed directories and a retry example.
- The original command and the post-processing pipe have separate exit codes. Run the pipe after a normal command exit, even if the command exits nonzero. On cancellation or timeout, keep captured output available for a later explicit follow-up.
- Store output on disk under the existing artifact root. SQLite stores the ID, ownership, lifecycle state, exit status, file reference, and byte counts. The model receives the opaque ID, a bounded preview, and a concise follow-up example.
- An arbitrary pipe command uses the existing Bash sandbox, scope, and approval policy. Passing an ID grants access to that log only within the conversation and Project authority that produced it.

## Model-facing examples

First instruction delivery for a Bash-capable turn with two worktrees and no default:

```text
Today's date: 2026-12-22

<env>
Execution platform: Linux
Command shell: sh
Bash working directories:
- /workspace/api — API
- /workspace/desktop — Desktop
Choose a working directory for each Bash command.
</env>
```

```js
return text(await bash({
  cwd: "/workspace/desktop/apps/client",
  command: "npm run test",
}));
```

For one granted worktree, replace the choices with its default and explain that a relative directory such as `apps/client` is optional. The agent can call `bash({ command: "npm run test" })` from the worktree root. The platform and shell describe where Sakti executes the tool. A Client running on a different OS does not change those fields.

On a retained session, changed environment or catalog instructions might look like this after the turn grants access to Build tooling:

```text
<sakti_turn_context>
Bash working directory: /workspace/api
Relative cwd starts at that worktree root.

Code Mode catalog updated.
Added: orchestration.launch, orchestration.status
Removed: specify.propose
Use api("orchestration") for the current signatures.
</sakti_turn_context>
```

This is the logical content of the update. Each adapter uses its existing serialization and instruction delivery. The actual catalog names and working directories come from the current role grant. A new or replaced session gets the full current environment and catalog.

```js
return text(
  await read({ path: "AGENTS.md" }),
  await ls({ path: "scripts" }),
);
```

Illustrative rendering with a sample tag and file content:

```text
read · AGENTS.md
[AGENTS.md#EXAMPLE_TAG]
1:# Sakti Code agent instructions
2:Use Forge for Rust builds and tests.

ls · scripts
dev.sh
smoke-host.sh
fixtures/
```

```js
return text(await bash({ command: "npm run test", pipe: "grep FAIL" }));
```

```text
bash · npm run test
Command exit: 1 · Pipe exit: 0
Output ID: run-7k3m2x9c4v8n

FAIL src/auth/session.test.ts

Search again: await bash({ id: "run-7k3m2x9c4v8n", pipe: "grep FAIL" })
```

```js
return text(await bash({ id: "run-7k3m2x9c4v8n", pipe: "grep -C 5 session.test.ts" }));
```

Follow-ups show the ID, command and pipe outcomes, and selected text. The one-line example appears on the initial run only. A run that expires or hits a retention cap reports that state explicitly. The examples use a short illustrative ID. Actual calls use the ID from the Host receipt.

## Phase 0 — Deliver execution context and make Bash `cwd`-only

- [ ] Build a small shared environment view at the Host's turn-grant boundary. Include the execution platform, the shell used for command execution, and either the default Bash directory or a list of allowed choices. Only advertise Bash details when the grant offers it. Use the execution Host's date initially and send a short update after the date changes, using the same date basis throughout the session. Keep date changes out of the standing instruction revision so midnight by itself does not replace a native session.
- [ ] Derive the view from the resolved grant and launcher. The Linux runner currently invokes a sandboxed `sh`. Read that contract from the runner rather than using the user's interactive shell or the Client's platform. Use a short Git detail only where the Host already knows it and it helps the active task. Do not run commands solely to populate the block.
- [ ] Define a stable virtual path per granted worktree. Resolve a prefix such as `/workspace/desktop` to the corresponding mount and validate the remaining relative directory under that mount. Ensure aliases are unique even when a Project has several worktrees. Never guess a worktree by matching a relative folder name. Accept relative `cwd` or an omitted value only when a default is known. Return current choices for a missing or stale selection without starting a command or requesting approval.
- [ ] Remove `project` from the Bash input schema, examples, validation, approval matching, and model guidance together. Other tools keep their current Project-selection rules. Sample a turn with one worktree, a multi-Project turn, and multiple granted worktrees for the same Project. Check that optional `cwd` defaults correctly and that ambiguous, stale, or out-of-grant paths fail before shell launch. When Phase 4 adds `id`, use the saved worktree identity for those calls.
- [ ] Deliver the environment through Sakti's named prompt assembly and existing provider adapters. Put it in the first native instruction delivery where supported or the initial injection on a fallback route. On a retained turn, send only the changed parts through the existing turn-context path, including `<sakti_turn_context>` where applicable. Re-deliver the full environment after session replacement and when existing compaction or context-drop handling calls for a refresh. Do not expose a raw environment-variable dump, credentials, or physical Host checkout paths.

**Exit criterion** — A model can copy a working directory from context, call `bash` without `project`, and run in the expected worktree. The context and the resolver use the same grant.

[Bash launcher and CWD resolution](../../apps/host/src/toolkits/workspace/bash.rs) · [Worktree grants](../../apps/host/src/toolkits/workspace/paths.rs) · [Instruction delivery state](../../apps/host/src/plan/native.rs) · [Fallback turn context](../../apps/host/src/harnesses/providers/vibe/continuity.rs)

## Phase 1 — Make `text()` variadic

- [ ] Extend the existing helper `text(...values)`. Format each defined argument in order, emit once, and return `undefined`, so both `text(value)` and `return text(value)` remain valid and the latter does not duplicate output. Preserve the existing explicit `return value` and console behavior. Keep automatic final-expression return outside this change.
- [ ] Use a single bounded rendering pass. Strings preserve their text, scalars render plainly, lists render as readable entries, and records render as labeled fields. Give null, empty containers, cycles, and unsupported or nonserializable values deterministic representations. Apply depth, entry, and output budgets before large temporary strings are built. Preserve UTF-8 and the existing outer token cap.
- [ ] Associate resolved tool results with their tool identity inside the helper. Keep it separate from the data the script receives. Apply tool-specific formatting to the original tool result, and use ordinary value formatting for transformed objects and values loaded from storage. Avoid inferring tool identity from field names that arbitrary objects can also contain.
- [ ] Verify single and multiple arguments, mixed values, ordering relative to earlier emissions, explicit structured returns, no duplicate output, and budget boundaries. Test the real helper host boundary.

**Exit criterion** — A model can pass mixed raw results to `return text(...)` without mapping fields or stringifying an object.

[Helper prelude](../../crates/codemode-helper/src/prelude.js) · [Helper output accounting](../../crates/codemode-helper/src/state.rs) · [Host response formatter](../../apps/host/src/toolkits/codemode/formatter.rs)

## Phase 2 — Give `read` and other common results readable views

- [ ] Prefer the `anchored_content` that `read` already returns. Use `content` when anchors are absent, including raw and pinned reads. Preserve the exact line anchors and the copyable text. Treat binary results and a truncated page explicitly. Preserve the information needed to request a following page. Never render both the numbered and plain copies of the same file to the model.
- [ ] Format `ls` as one name per line with a trailing slash for directories. Format `find` as paths, `grep` as locations and matches, edits as diffs or changed paths, and CodeDB, skills, and web results as their relevant text or lists. Use concise outcomes for action receipts with recognized fields. Use generic bounded rendering for unfamiliar shapes.
- [ ] Leave tool return types and raw Context Inspector receipts intact. The shared chat accordion continues presenting plain file content. Include fixtures that compare model output, chat display, and the persisted result for the same call.
- [ ] Use the anchored excerpt in a test to construct a real `hashline_edit`. Verify that the same file can be used for `apply_patch` and `edit` by following the fallback instructions. Include a raw reread with whitespace-sensitive text.

**Exit criterion** — A single anchored read gives the model the evidence needed for hashline editing, and raw text remains available for exact patch or replacement context.

[Read and directory result shapes](../../apps/host/src/toolkits/workspace/scan.rs) · [Workspace prompt sources](../../crates/runtime-contract/prompts/tools/workspace/) · [Chat formatter](../../apps/client/src/domains/chat/tool-output.ts)

## Phase 3 — Persist Bash output incrementally

- [ ] Extend the existing artifact storage for command logs. Preserve IDs and readers for historical script and Bash overflow artifacts. Give saved Bash logs their own metadata as needed so a generic artifact ID cannot be used as a Bash output ID.
- [ ] Reserve the ID after dispatch is admitted. Spool combined stdout and stderr to a private Host-owned file as the shell runs. Keep memory bounded, produce a preview separately, and finalize once the process tree has settled and capture has drained. Keep an explicit lifecycle for in-progress, completed, interrupted, truncated, and expired output. Expose a stable ID for available captured output on success, failure, timeout, and cancellation.
- [ ] Record original command and exit status, owning scope/conversation, Project and worktree identity, byte count, and truncation state. Keep the log file outside the worktree and pass no Host file paths to the model or shell. Keep original bytes on disk and use the existing UTF-8-safe preview representation for display.
- [ ] Enforce per-run and total retention limits with a policy that never evicts an active writer or in-use reader. When a log reaches its cap, keep draining the process, record the log as incomplete, and preserve the process outcome. Finalize recoverable partial files after restart and remove abandoned files through the same retention mechanism. Start quota tuning from the current capture limit and test deliberately above it.
- [ ] Verify one on-disk log per admitted execution, no full output in SQLite, a reopened ID after Host restart, partial output on stop and timeout, consistent cleanup on capture errors, and explicit feedback for unavailable or expired logs.

**Exit criterion** — A later turn can access the same bounded log even when the original output fit inside the preview or the command failed.

[Bash capture](../../apps/host/src/toolkits/workspace/bash.rs) · [Artifact store](../../apps/host/src/db/codemode.rs) · [Existing artifact reader](../../apps/host/src/toolkits/codemode/artifacts_http.rs)

## Phase 4 — Add post-processing to the existing Bash tool

- [ ] Represent `command` and `id` as mutually exclusive input shapes in the live catalog and validate them before approval, filesystem access, or process launch. `command` accepts `cwd` and `timeout_ms` as optional fields. Remove the Bash `project` argument from the public schema and its tutorial. An `id` lookup resolves the original scope and worktree from the receipt, with no destination override.
- [ ] Resolve `cwd` before approval from the same Host worktree grant used to build the model's context. Virtual paths such as `/workspace/desktop/apps/client` select an exact granted worktree and a directory beneath it. Keep aliases unique within the grant, including when one Project has more than one granted worktree. Apply existing path validation to the relative directory and use the resolved worktree and directory in the approval receipt and sandbox. Test default, explicit, missing, and stale paths across single-worktree and multi-worktree turns.
- [ ] With `command` and `pipe`, finalize the original log before starting the pipe. With `id` and `pipe`, open the finalized log and run only the pipe. Feed the file to the sandboxed process on stdin, and leave the original log immutable. Validate the saved output's owner and current grant before opening it or starting the pipe.
- [ ] Use the existing Bash launcher, approval policy, timeout, cancellation, and process cleanup. Show the actual command and pipe in the approval request when both are submitted together. Scope session approvals to the complete operation so an earlier approval for one command or pipe cannot approve a different one. A failed or denied pipe leaves the command receipt and output ID available.
- [ ] Return distinct original command and pipe statuses, bounded visible output, and the same output ID on every follow-up. Distinguish a pipe with no matches, a failed pipe, a failed test, and an incomplete log. Never treat a successful pipe as evidence that the test passed. When cancellation prevents delivery of a tool result, keep the ID on the durable tool activity so the next turn can reference it without rerunning the command.
- [ ] Verify with a fixture that increments a counter once and produces many log lines. Run it with a pipe, change the pattern twice through separate ID calls, and assert the counter is still one. Cover exit combinations, quoting, stdin, independent readers, foreign IDs, approval changes, expiry, and restart. Verify an ID-only request reads the log without starting a shell.

**Exit criterion** — An agent can repeatedly use familiar `grep`, `sed`, or `tail` commands against the same output without repeating the original computation.

[Bash discovery schema](../../apps/host/src/toolkits/codemode/catalog.rs) · [Bash dispatch](../../apps/host/src/toolkits/codemode/mod.rs) · [Approval policy and receipts](../../apps/host/src/toolkits/codemode/approvals.rs)

## Phase 5 — Make discovery and catalog changes easy to follow

- [ ] Keep static tool guidance in the named prompt sources and build the live catalog from the resolved turn grant. Use the same canonical names and projected schemas for callable JavaScript bindings, instructions, and discovery. Render a short overview up front with commonly used tools and their callable names. Show namespace summaries so the agent can find the correct tool family without loading every signature.
- [ ] Teach `return text(...values)` as the default in the Code Mode turn guide and outer tool description. Put a one-result example and a multi-result example in the live guide, using only the tools granted for that turn. Say that `text()` already formats raw results and the model should pass values directly with no `JSON.stringify`. Reserve plain `return value` for intentional structured output. Update current discovery examples to use the same convention and preserve legacy script behavior.
- [ ] Preserve the existing `api()` forms and plain-text replies. An overview lists the offered functions and namespaces. A namespace lookup or ranked query shows exact callable paths and signatures from the granted set. An exact name lookup shows its current signature, usage guidance, and one working, copyable call. Use `bash(...)` for a bare function and `codedb.context(...)` for a grouped function. Keep existing useful examples available when a tool has more than one important input shape. No new discovery tool is needed.
- [ ] Build a deterministic view of what the model was shown, including visible tools, displayed signatures, namespace summaries, and the actual guide examples. Track it in the existing session delivery state, scoped to the physical provider session. Never use that state as authorization. Compare the current view with the last one known to have been delivered. A capability change must not depend on the agent remembering an earlier instruction.
- [ ] For retained sessions, send a compact update for added, changed, and removed catalog entries. State which signatures are replaced and which calls are no longer available. Send examples again only for entries whose model-facing guidance changed. If the prior view cannot be established, a session is replaced, or a delta would be less clear than a full catalog, send the current full catalog. A turn that loses its entire catalog should explicitly state that Code Mode tools are no longer available.
- [ ] Reuse existing delivery, compaction, and restart handling. A new physical session gets the full current baseline. An unchanged retained session gets neither the environment block nor a duplicate catalog. A retained session with new worktree choices or a changed catalog gets an update in turn context, using a native instruction update where supported. When the adapter cannot update system instructions, deliver the update through its existing fallback turn-data channel. Preserve the current user message without wrapping it in additional boilerplate. Record delivery through the existing observation path so an update that never reached the runtime is not treated as delivered.
- [ ] Exercise a Specify-to-Build grant change on the same Leader conversation, including a removed tool and a changed signature. Verify that the removed binding is unavailable even if the model calls it from old history. Test unchanged turns, a day change without catalog churn, worktree changes without schema churn, native session replacement, and a compaction-triggered refresh under the existing continuity policy.

Illustrative exact lookup output for `api("bash")` after saved logs are available:

```text
bash(args:
  | { command: string; cwd?: string; pipe?: string; timeout_ms?: number }
  | { id: string; pipe?: string }
): Promise<BashResult>

Run a shell command once or inspect a saved command log.
Use cwd from the current environment instructions.
await bash({ command: "npm run test", pipe: "grep FAIL" })
await bash({ id: "run-7k3m2x9c4v8n", pipe: "grep FAIL" })
```

The actual signature should include the implementation's result shape. The examples are discovery detail. The initial instruction block and each result should teach just enough to avoid routine discovery calls.

**Exit criterion** — A model sees exactly what it can call, has a working example when needed, and learns which tools changed without repeatedly reading the full instructions.

[Current discovery and guide rendering](../../apps/host/src/toolkits/codemode/declarations.rs) · [Named instruction sources](../../crates/runtime-contract/src/prompts/tools.rs) · [Leader continuity](../../apps/host/src/missions/specify/leader_native.rs) · [OpenCode comparison](../research/opencode-code-mode.md)

## Phase 6 — Verify the workflow at the model boundary

- [ ] Update the shared Code Mode description, the `api("bash")` tutorial, and the read/edit guides. Keep the model instructions short. Run an expensive command directly, put downstream filtering in `pipe`, and reuse the Output ID when the search changes. Explain that a shell pipeline inside `command` has already discarded any upstream lines filtered out there.
- [ ] Put the exact compact hint in the Bash result, `Search again: await bash({ id: "<id>", pipe: "grep FAIL" })`. Show it on initial command results with available saved output so the model can follow the workflow without another discovery call. Keep the hint visible when the result body is clipped by the output budget.
- [ ] Verify model-facing fixtures at the adapter boundary for Pi, Codex, and Vibe on supported Code Mode routes. Capture the first instructions, unchanged follow-up, worktree change, tool-catalog change, and replacement or refresh. Check the advertised Bash alternatives against what the Host accepts. Keep provider integration separate from the formatter.
- [ ] Include an Onboarding or Worker turn with a default worktree, a multi-Project Leader turn without a default, and a role without Bash authority. Verify that the first two use the requested worktree and the third sees no Bash choices, guidance, or callable binding. Include an Onboarding kickoff that reads `AGENTS.md` and lists a directory, and check that the model gets one anchored result while chat shows plain text.
- [ ] Run workspace formatting and targeted helper, runtime-contract, Code Mode supervisor, Bash approval, raw-context, and client tests in the pinned environment. Run a controlled end-to-end test with one expensive command and a follow-up that changes the filter. Use its execution counter and both captured model payloads to confirm reuse.

**Exit criterion** — The agent sees an anchored read and a directory listing in readable form. It runs the test once, reads its saved output with multiple filters, and can distinguish the test outcome from each filter outcome.

[Runtime prompt sources](../../crates/runtime-contract/prompts/) · [Code Mode bridge tests](../../apps/host/tests/codemode_supervisor_and_bridges.rs) · [Bash approval tests](../../apps/host/tests/codemode_bash_and_approvals.rs) · [Tool output UI tests](../../apps/client/src/domains/chat/__tests__/ToolDetails.test.tsx)

## Worktree path reliability gate

This gate applies when integrating the Bash batch. The file, edit, and CodeDB cases below describe the follow-up extension beyond the current batch.

### Trace of the current behavior

1. The Code Mode port builds its model-facing guide from the configured policy and role. At tool dispatch the supervisor can obtain a different effective policy from the domain dispatcher. The Build Leader can add a Worker worktree after takeover. A turn-start list of working directories can therefore become stale during the same turn. [Guide assembly](../../apps/host/src/toolkits/codemode/port.rs#L243) · [Effective dispatch policy](../../apps/host/src/toolkits/codemode/supervisor.rs#L1124) · [Dynamic worktree registration](../../apps/host/src/missions/specify/bindings.rs#L1000)
2. The input validator and approval path have separate jobs. An invalid or ambiguous cwd should fail with usable feedback before asking for approval. The actual command must execute in the same pinned worktree and subdirectory that approval displayed. If the effective grant changes before dispatch, recheck the selected identity and reject or request fresh approval as required. [Approval dispatch](../../apps/host/src/toolkits/codemode/supervisor.rs#L1128) · [Command dispatch](../../apps/host/src/toolkits/codemode/supervisor.rs#L1220)
3. The Linux runner mounts the selected tree at `/workspace` inside the shell. A model-facing alias such as `/workspace/desktop` belongs in the `cwd` argument. Inside `command` and `pipe`, use relative paths from the resolved directory. The shell can report `/workspace/apps/client` from `pwd` when the input was `cwd: "/workspace/desktop/apps/client"`. Treat those paths as separate views of the same worktree. [Sandbox mount and chdir](../../apps/host/src/toolkits/workspace/bash.rs#L389)
4. Shell output from a successful launch does not prove the selected worktree was correct. Use fixtures with distinct sentinel content in two worktrees that share the same relative directory. Each assertion must check the sentinel and the process counter, not just exit status or printed cwd.

### Rules for model guidance and recovery

- Put the working example alongside the worktree choices. With one default, lead with `await bash({ command: "npm run test" })`. With several, show `await bash({ cwd: "/workspace/desktop", command: "npm run test" })` and say to use relative paths inside the command. Generate the alias in the example from the actual grant. A tool-free role gets neither example.
- Reuse the exact displayed alias in errors and output when the result can carry a safe worktree label. On an omitted, stale, or unknown cwd, return current allowed choices and one corrected call. When multiple mounts are possible, explain that the sample is a choice rather than a default. A newly granted Worker worktree should provide a copyable alias in the tool receipt or next context update. A revoked or replaced alias must not silently target a different worktree.
- Treat habit-driven mistakes as recovery cases. An old `project` key can be rejected with a short instruction to use `cwd` and the current choices. A physical checkout path is rejected with the virtual alternative when identifiable from the current grant. Never suggest a secret Host path. An ID follow-up with `cwd` gets a corrected `id`-only example since log replay carries its original worktree.
- Do not auto-rewrite `cd` or paths inside shell source. If the model puts a tool alias inside the command and it fails, a retry can use the alias in `cwd` and a relative command. Keep the command and tool status accurate. A production command that has already run should only be retried on explicit model intent, never as an automatic recovery for output filtering.

| Deterministic case | Required result |
| --- | --- |
| One default mount, no cwd | Runs once at that worktree root. |
| Valid relative subdirectory in one mount | Runs at that subdirectory and uses the expected sentinel. |
| Two mounts with the same relative subdirectory | Each virtual cwd runs only in its selected mount. An omitted or relative-only cwd fails before approval or launch and returns choices. |
| Stale alias, duplicate display names, or mount revoked during approval | Choice is refreshed or the call fails. No command runs against the wrong checkout. |
| New Leader takeover within a turn | Current receipt or the next turn exposes the new valid alias. Scope is verified at use. |
| Model repeats the old `project` key or passes cwd to `bash({ id })` | Predictable validation error with one corrected example. No second process starts. |
| Original test exits nonzero, filter finds a failure, then a second filter finds nothing | One test execution. Original command outcome and both independent pipe outcomes remain distinguishable. |

### Follow-up file, edit, and CodeDB path standardization

- Use the same virtual prefix parser before resolving a tool's worktree. Keep that branch distinct from existing permitted external absolute reads. A virtual-looking path with an unrecognized alias must fail as a virtual path instead of falling through to Host filesystem access.
- Return the exact accepted virtual path on multi-worktree reads and in hashline anchors. `hashline_edit` must resolve the returned anchor to the same canonical file and verify its existing tag. Use `cwd` for a patch with relative paths and keep one patch within one granted worktree. CodeDB queries without a path use the same cwd selector at the index boundary. Preserve pinned reads and index scope for Verify.
- Test a two-worktree round trip with identical relative filenames and different content. Read each by its virtual path, edit only the selected file using its returned anchor, reread in raw mode, and repeat with the two fallback edit methods. Verify that paths returned by listings and search are usable in follow-up calls, and that cached CodeDB results remain tied to the selected worktree.

### Live-model acceptance after deterministic checks

Run on isolated disposable repositories. Select a working smaller model from an installed runtime, record its exact provider, model, and effort, and run the same ordinary user requests in fresh and resumed sessions. The fixtures should have distinct sentinels and an execution counter. The user prompts must describe the coding task in natural language and must not teach the tool names, argument keys, or alias.

1. Ask for a test from a single Project's subdirectory, then ask to inspect the output with a different filter. Check the actual tool calls and assert the test ran once.
2. Ask for a test in one of two Projects with the same relative subdirectory. Verify the selected sentinel. Exercise at least one malformed call through deterministic replay regardless of whether the live model makes that mistake.
3. Change the allowed worktree between turns and ask for a task in the new checkout. Verify that the native or fallback update reached the runtime and that no call escaped the grant.
4. After path standardization extends beyond Bash, ask for one file change in one of two worktrees and check the actual read-to-edit sequence and both worktree diffs.

Report valid first calls, corrections after errors, wrong-worktree executions, repeated test runs, and unexpected discovery detours. Repeat the representative scenarios across fresh sessions. Require zero wrong-worktree executions and zero duplicate test runs. A smaller model's first-call success rate is measured evidence, not a guarantee from the tool schema. When provider execution is unavailable, report the deterministic result separately from the pending live-model check.
