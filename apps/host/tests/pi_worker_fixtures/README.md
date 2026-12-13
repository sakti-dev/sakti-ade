# Pi Worker + CodeDB acceptance

Apply the bridge and Pi patches together. The following regression target uses
an isolated Python stdio endpoint, a controlled Pi registry and the real Host
adapter. With Node on PATH the registry driver also imports the exact staged
Host extension; without Node the Python peer simulates activation only.
Neither path proves that the pinned Pi connector works.

```sh
nix develop .#cargo -c node --version
nix develop .#cargo -c env -u CARGO cargo test --locked -p sakti-host --test pi_worker_adapter
```

## Real Pi 0.99.0 gate (manual, not run by the above target)

Use a disposable Linux account, systemd user scopes and cgroup v2, trusted
Git, Node >=22.19.0, managed Pi ACP 0.0.36 and the Host-resolved native Pi
0.99.0. Use a private disposable data root and dedicated Worker Settings slot,
never ambient provider keys. Live Full Access can edit files and incur charges.
Use an explicit supported provider/model and thought_level, e.g.
`openai/gpt-5.4` and `high`; this is a proposed selection, not an observed run.

1. Install the verified CodeDB 0.2.5866 executable at the bridge's private
   `tools/bin/codedb` location. Use two approved Worker checkouts of a small
   test project with different sentinel symbols, a caller and a runnable test.
   Include harmless file-marker canaries in project `.pi/extensions/` and
   a same-name project `.pi/mcp.json`. Do not approve project resources.
2. Start a managed Full Access Work Slice via the ordinary Host. Ask it to
   use CodeDB status, context, explain and callpath to locate its sentinel
   and caller; confirm by read, make a small approved edit, use write for a
   test and run that test with bash. Check the committed result. Repeat cold,
   warm, just after an edit, and after refresh. Check the sibling sentinel is
   unavailable through the bridge and explicit unrelated project selectors
   fail. Log duplicate shell searches, call latency and result byte counts.
3. For native evidence use a **separate local integration harness**, not
   production registration. Mirror the event/ack sequence in `codedb.rs::native`
   with a real managed installation: use the real harness locator and
   `worker_server`, Cargo's actual Host executable, real owned-scope recovery
   and a clean Host-authorized fixture attempt. Do not use the test wrappers'
   fake node, controlled endpoint or Scope. Drive `pi::native_verified` and
   `pi::native_port` twice, first Open on the empty private attempt store,
   then a fresh operation with the same store and verified ID, current-only
   follow-up and no history. Require successful `switch_session`, exact ID,
   cwd, slot generation and policy, one prompt per dispatch, and a new
   successful CodeDB call **after** switch on each operation. The shared
   restart matrix alone neither provisions CodeDB nor asks for this call.
4. Check locally at the adapter boundary: no foreign canary runs, no MCP
   process before dispatch, and no provider key or SAKTI_* variable in the
   stdio child. Require the child in Pi's process group and owned cgroup,
   clean EOF, no surviving process or leftover operation HOME. Repeat with
   cancellation. Any process escape or failed reaping blocks acceptance.
5. Without the binary, require the four base tools and no CodeDB guidance.
   With a cold, stale or interrupted backend, require direct reads and
   scoped literal search to work without retrying the prompt. Repeat in
   both restricted modes: no MCP registration, unchanged approval hooks.

## Evidence to report

Record one sanitized row per route and index state: observed `get_state`
provider/model and thinkingLevel (no aliases), pins, **actual complete tool
name list**, calls, status, scope/canary/fallback results, timings and
pass/fail/blocker. Do not publish session IDs, paths, payloads or credentials.
Compare the active extension witness to RPC system declarations (replay
toolsRemoved before toolsAdded over prior history; no delta means unchanged)
and correlate toolCall, execution and toolResult IDs. A registration, marker
or model claim alone is not evidence of tool execution.

Expected base: `read`, `bash`, `edit`, `write`. Direct core:
`mcp__codedb__codedb_context`, `mcp__codedb__codedb_explain`,
`mcp__codedb__codedb_callpath`, `mcp__codedb__codedb_list_dir`,
`mcp__codedb__codedb_status`. Optional only: `mcp__codedb__codedb_search`,
`mcp__codedb__codedb_symbol`, `mcp__codedb__codedb_callers`,
`mcp__codedb__codedb_outline`, `mcp__codedb__codedb_read`. No other tools.

Pin references: [CLI isolation](https://github.com/earendil-works/pi/blob/v0.99.0/packages/coding-agent/docs/cli.md),
[registry filtering](https://github.com/earendil-works/pi/blob/v0.99.0/packages/coding-agent/src/core/agent-session.ts#L3193-L3286),
[dynamic MCP and shutdown](https://github.com/earendil-works/pi/blob/v0.99.0/packages/coding-agent/src/extensions/mcp/index.ts#L811-L854),
[transcript deltas](https://github.com/earendil-works/pi/blob/v0.99.0/packages/ai/src/utils/transcript.ts#L131-L151).
The [stdio transport](https://github.com/earendil-works/pi/blob/v0.99.0/packages/mcp/src/transports/stdio.ts#L83-L101)
requests detached processes through [cross-spawn](https://github.com/moxystudio/node-cross-spawn/blob/v7.0.6/index.js).
Verify the existing Host child preload is effective in the actual bundle;
never relax the kernel guard or scope checks to make it pass.
