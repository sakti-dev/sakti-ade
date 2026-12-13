# Vibe + CodeDB: conformance gate

**Stock Vibe 3.2.1 stays on the original Worker profile.** A missing descriptor
and an unsupported pin both mean MCP off, an empty ACP server list, no new
prompt text and no change to the existing native policy digest. There is no
environment, repository, provider-declared capability or command-line opt-in.
Do not enroll the native adapter on the strength of these tests.

## Why this pin is blocked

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

## Offline regression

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

## Opt-in real-pin procedure (local Linux only)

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
   `mcpServers: []`, original guidance and unchanged Plan/Specify/probe.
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
