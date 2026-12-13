# Vibe + CodeDB: terminal fallback and separate native gate

**Stock Vibe 3.2.1 stays MCP-off.** The managed Full Access Worker can get
a private terminal command and short navigation hint; neither changes the
ACP server list, shell permission checks or the native policy digest. With
no usable descriptor, preserve the original command, prompt and policy.
There is no environment, repository, provider-declared capability or
command-line opt-in. Do not enroll the native adapter on these results.

## Terminal command (shipping Worker only)

The Host adds one private directory to the launch PATH. Example syntax:

```sh
sakti-tool call codedb_context '{"task":"find the cache entry point"}'
printf '%s\n' '{"query":"read_cache"}' | sakti-tool call codedb_search -
```

Use a single object. The existing closed CodeDB schemas, local-only mode,
worktree projection and 12-second broker deadline apply. The helper bounds
requests to 16 KiB, output frames to 1 MiB and a command to 20 seconds.
Successful stdout is a JSON MCP tool result, not a JSON-RPC envelope;
`isError: true` also produces a result with nonzero status. Invalid,
unavailable or interrupted commands can fail without output. Continue with
direct reads and scoped literal search; never send a second Worker prompt.

A bound Unix socket only starts listening after dispatch. The first admitted
helper starts the existing bridge inside the provider group and cgroup,
with null stdio and cleared credentials. The Host checks the helper and
bridge executable, peer PID, group, cgroup and checkout, then supplies a
fixed descriptor. One MCP session keeps its scanner across command exits
and idle gaps until a changed view, failure or revocation. Closing the
Host stream cancels active work. The existing group subreaper and managed
scope remain the final backstop; no detached service or public MCP port.

**Evidence:** use Host INFO JSON on stderr, not ACP titles, a shell exit,
or model text. Keep only `fields.event == "worker_codedb_call"`. Group by
`operation_id`, `call_id` and canonical `tool`; require `phase=accepted`, then
`dispatched` (a private receipt after the scanner write), then `completed`
with `dispatched=true` and `outcome=ok`. Other outcomes are `tool_error`,
`unavailable`, `transport_error`, `timeout` and `cancelled`. No received
receipt is not proof the scanner did nothing. No arguments, responses,
paths, private socket addresses, secrets or session tokens are recorded.
This is a Host trace, not a persisted Client transcript change.

### Reproducible checks (Linux, both patches applied)

```sh
nix develop .#cargo -c env -u CARGO cargo test --locked -p sakti-host --test codedb_bridge codedb_vibe
nix develop .#cargo -c env -u CARGO SAKTI_TEST_CODEDB="$SAKTI_HOST_DATA_DIR/tools/bin/codedb" \
  cargo test --locked -p sakti-host --test codedb_bridge command_tests::codedb_vibe_real_scoped_broker -- --ignored --exact --test-threads=1
```

The first check uses the actual Host CLI, a Python provider and a
test-process MCP endpoint with a deterministic scanner. It checks pre-arm
failure, cancellation during a dispatched query, warm PID reuse and
refresh, path and foreign-group denial, regrant and unavailable fallback.
The second is opt-in: provision the [verified Linux pin](../../../../docs/development.md#provision-local-codedb-for-full-access-workers-linux)
and run the test alone on an executable temporary filesystem. It launches
the real broker and scanner under a controlled provider and checks group
cleanup. Neither is evidence of real Vibe or model behavior.

### Opt-in live Vibe terminal gate (not run here)

1. Use a disposable private Host data root, user systemd/cgroup v2,
   Landlock ABI 3+, managed Vibe 3.2.1, the verified pin above and an
   authorized test credential. Live calls can incur charges. If the
   shipping Worker cannot authenticate, mark **blocked**. Do not copy
   credentials, hand-edit auth state or enroll a native candidate.
2. Set `SAKTI_HOST_DATA_DIR` to that root. Start the ordinary Host with
   `nix develop .#cargo -c env -u CARGO cargo run --locked -p sakti-host`.
   Keep INFO enabled. Filter the Host stream locally, for example
   `jq -Rc 'fromjson? | .fields | select(.event=="worker_codedb_call")'`.
   Record only version, model, profile, operation/call IDs and outcomes.
3. Create two disposable sibling linked Worker checkouts using normal Work
   Slices. In each accepted tree before dispatch, give `src/cache.rs` a
   function `load_cache` calling a different unique private function. Do
   not include the private names in the task or the shared base. Submit
   this ordinary Full Access Vibe task once per checkout:
   > Which function does load_cache call to decode a cache entry? Return its exact name and the file defining it.
4. Require the three matching Host records above and the right unique
   definition for each checkout with no sibling result. Check MCP remains
   off, the command is reachable via normal Bash, and helpers, broker,
   Git and scanner remain in the admitted group/scope. If Bash loses PATH,
   rejects execution or the model never calls the helper, the live gate
   has **not** passed. Do not bypass permissions or retry a sent prompt.
5. For a separate edit task ask the Worker to locate the decoder, change
   its name and recheck its callers. Check scanner reuse for two unchanged
   queries and a fresh result after the edit. Cancel another active query,
   shut down and restart. Require empty old scopes, no live scanner, no
   usable old command, and a new grant only for a newly admitted operation.
6. In a fresh disposable root leave the indexer unprovisioned; repeat the
   ordinary task. Require a correct direct-read/literal-search answer,
   unchanged permissions and no successful CodeDB event. For cold-index
   fallback, keep the pin but hold a separate legitimate bridge lease on
   that checkout during the task. Require non-success evidence if called,
   no stale result and no second prompt. Record any unobserved case as
   pending. The fixtures and this procedure are not a live pass.

## Native MCP gate: why this pin is blocked

Source inspection, not a live result. Checked the published
[Vibe 3.2.1 source](https://pypi.org/project/mistral-vibe/3.2.1/#files)
(SHA-256 `727716d7364409d5b9526aa0c644c7915e0da1c4e13c421e62c37e39047cdc7a`)
and its pinned [MCP SDK 2.3.0](https://pypi.org/project/mcp/2.3.0/#files)
(SHA-256 `8b147a50441cf059dc88c684e0aeed3687f0aa0f39c6cde7b90330effd2b34d8`).

* [ACP new and load](https://github.com/mistralai/mistral-vibe/blob/v3.2.1/vibe/acp/agent.py#L710-L820)
  project stdio into session overrides. In `vibe/app_server/_runtime.py`,
  `_project_session_mcp_server` preserves the command as a one-element
  vector and keeps args separate. `vibe/core/config/vibe_schema.py` replaces
  enabled tools, concatenates denials and **unions MCP servers by name**.
  An empty list does not remove other sources. The admin layer can override
  local settings; ACP's model/mode options do not attest to server isolation.
* `harness/runtimes/python/python/mistralai_vibe_local_harness/vibe/_mcp_transport.py`
  uses the SDK's `stdio_client`. In `src/mcp/client/stdio.py:329-349`, that
  client requests a new POSIX session. Host containment in
  `src/harnesses/process.rs` denies `setsid`. Do not drop this fence.
* The required unified harness filters on **display** names (e.g.
  `codedb_codedb_context` in `_mcp_naming.py`), but
  [`_integration_tool_groups`](https://github.com/mistralai/mistral-vibe/blob/v3.2.1/harness/runtimes/python/python/mistralai_vibe_local_harness/vibe/_host.py#L7127-L7150)
  assigns MCP entries programmatic exposure only. Discovery and
  `run_typescript` access to `tools.mcp_codedb.codedb_context` cannot substitute
  for a direct model tool. The experimental target runtime has no MCP.
  The core's `tools/resolved/mod.rs::build_top_level_tools` filters on direct
  exposure. `vibe/app_server/_unified_permissions.py` maps the four allowed
  built-ins to direct files and the Unix shell, including process operations.

## Native MCP offline regression

From the repository root after applying the bridge and both adapter patches:

```bash
nix develop .#cargo -c env -u CARGO cargo test --locked -p sakti-host codedb_vibe
nix develop .#cargo -c env -u CARGO cargo test --locked -p sakti-host --test harnesses_service --test acp_process_scopes --test worker_native_resume
```

The first command drives the production port and candidate new/load through
synthetic managed receipts, a controlled scope manager, an ACP subprocess and
a real stdio MCP exchange with a deterministic endpoint. The peer stays in
the existing process group. It checks a literal argv with spaces and shell
characters, tool ceilings, worktree sentinel, cold and disappeared endpoints,
profile isolation, forbidden project config and one dispatch. This is adapter
evidence only, not real Vibe, real CodeDB or model conformance.

## Native MCP opt-in procedure (local Linux only)

1. Use a dedicated test login with user systemd/cgroup v2, a disposable
   private Host data root and a non-sensitive Git checkout with two branches.
   Use the normal managed 3.2.1 install and the verified CodeDB provisioning
   in [development.md](../../../../docs/development.md). Check the managed
   lock for `mistral-vibe==3.2.1` and `mcp==2.3.0`. Never point the test at
   production data or copy a Plan login; live calls can incur charges.
2. Start `nix develop .#cargo -c env -u CARGO cargo run --locked -p sakti-host`
   against that isolated `SAKTI_HOST_DATA_DIR`. Select Full Access Vibe and
   record the exact model ID and thinking level. Use only an authorized,
   managed test credential. If missing, record **blocked**, not a pass.
   In this snapshot Worker Settings has no managed Mistral slot for the
   native path. Do not fabricate `worker-auth.json` or change enrollment.
3. With the gate closed, inspect the launch and ACP request in a local
   debugger (never dump credentials or environment). Expect MCP off,
   `mcpServers: []`, no native MCP guidance and unchanged Plan/Specify/probe. The terminal
   hint is separate and only present with an active command grant.
   A local Work Slice should still be able to read, edit and run tests.
4. Before considering any future pin, require upstream support for
   same-scope stdio, direct tools and an exclusive server list. In an isolated
   conformance build with those properties verified, capture the effective
   model tool names, not just `tools/list`. Check one absolute Host stdio
   server with empty overrides, all five core tools directly callable, no
   native grep or foreign MCP, and retained read/edit/write/bash. Exercise a
   fresh Work Slice and an independently approved candidate load with the
   same scoped checkout and native ID. Keep all process and dispatch fences.
5. Ask for distinct per-worktree symbols and a call path; require an actual
   scoped tool call and no sibling result. Edit and refresh, try an escaping
   path, remove the backend, and require direct read/literal shell fallback
   without a second prompt. Repeat with a project `.vibe/config.toml`: no
   provider launch. Record only sanitized outcomes, version/model/profile,
   call counts and missing evidence. Reap owned scopes before cleanup.
