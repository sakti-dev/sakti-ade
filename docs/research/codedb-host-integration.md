# CodeDB as a built-in Sakti capability

## Recommendation

Sakti should supply CodeDB automatically to eligible agent sessions, bind it to the checked-out source the agent is working on, and make it the default for navigating code. Use the upstream CodeDB MCP server behind a Host-managed bridge. The Client can display these calls as **CodeDB** alongside Sakti's other built-in tools. Installation, indexing, and provider registration belong to the Host.

The first milestone covers **Pi and Mistral Vibe** Workers. They share the Host bridge, checkout policy, and acceptance tests. Each adapter controls the model's tool list through its own provider interface.

## What the archived Host did

The Electron implementation at `b9c0b0da13bca687e7ffd74c58bd0fdf8894f644` already covered much of the lifecycle.

- **Distribution.** Desktop packaging fetched pinned platform binaries and verified checksums. The runtime preferred the binary on PATH, followed by the managed copy and the bundled copy. A managed updater could fetch newer releases. [Packaging](/home/eekrain/CODE/sakti-code-old/apps/desktop/scripts/fetch-codedb.mjs:27) · [Binary resolution](/home/eekrain/CODE/sakti-code-old/packages/server/src/codedb/codedb-bundle.ts:256)
- **Session registration.** The runtime added CodeDB as a separate stdio MCP server beside Sakti's own tools. It launched `codedb <workspace> mcp` when the workspace passed a source-file heuristic. The session prompt inferred CodeDB availability from the server list. [Runtime wiring](/home/eekrain/CODE/sakti-code-old/packages/server/src/runtime.ts:155) · [Workspace selection](/home/eekrain/CODE/sakti-code-old/packages/server/src/codedb/codedb-workspace.ts:148) · [Chat setup](/home/eekrain/CODE/sakti-code-old/packages/server/src/hub/chat-hub.ts:1478)
- **Worktree indexes.** The Host warmed indexes asynchronously when Projects were opened or registered. Mission and Worker worktrees could inherit a snapshot from their parent checkout, and worktree teardown pruned their indexes. The clone path copied index files, removed a daemon lock, and rewrote the project marker. [Project warmup](/home/eekrain/CODE/sakti-code-old/packages/server/src/server/chat-server.ts:821) · [Worktree seeding](/home/eekrain/CODE/sakti-code-old/packages/server/src/codedb/codedb-index.ts:515) · [Worker setup](/home/eekrain/CODE/sakti-code-old/packages/server/src/orchestration/dag-scheduler.ts:3383) · [Teardown](/home/eekrain/CODE/sakti-code-old/packages/server/src/worktree/worktree-manager.ts:325)
- **Agent behavior.** A permission guard redirected recognized native searches and some shell searches over indexed code. It allowed exceptions such as small direct reads and unindexed files. It used synchronous CodeDB probes for some path decisions. Full Access disabled enforcement even when CodeDB was attached. Explore could receive a CodeDB-only MCP list, with the exploration directory resolved from the caller's workspace. [Permission guard](/home/eekrain/CODE/sakti-code-old/packages/server/src/codedb/codedb-guard.ts:627) · [Full Access check](/home/eekrain/CODE/sakti-code-old/packages/server/src/hub/chat-hub.ts:2246) · [Explore registration](/home/eekrain/CODE/sakti-code-old/packages/server/src/hub/chat-hub.ts:6343)

## What makes it feel built in

1. **Use the session's actual checkout.** Plan receives CodeDB when it explores one or more selected registered Projects. Specify uses the Mission's checkout for each selected Project. A Worker uses its Work Slice's worktree, so fresh changes and generated files can be checked in the same place it edits. Persist the effective scope so resume recreates the same capability.
2. **Let the Host own the tool surface.** Ship or provision a pinned binary, probe availability, warm indexes in the background, and start or reconnect the bridge on session creation and resume. Expose `codedb_context`, `codedb_explain`, `codedb_callpath`, `codedb_list_dir`, and `codedb_status` directly. Keep targeted search, symbols, reads, callers, and outlines available through provider tool discovery or a larger direct list where discovery is absent. Use the tool names the provider actually presents in a short session instruction. [CodeDB tool profiles](https://github.com/justrach/codedb/blob/main/docs/mcp.md)
3. **Enforce the checkout scope at the bridge.** CodeDB accepts a per-call `project` argument and can use MCP roots. The bridge should resolve any Project selector against the session's authorized checkouts, validate tool paths and symlink resolution, limit the exposed tools, and constrain the backend process to those checkouts and its index storage. CodeDB's smaller tool profile changes what is listed while hidden tools can still be dispatched. Use local semantic search by default, with explicit opt-in for hybrid search, which can send source excerpts or queries to remote embedding services. [CodeDB root resolution and profiles](https://github.com/justrach/codedb/blob/main/docs/mcp.md) · [CodeDB data and privacy](https://github.com/justrach/codedb#data--privacy)
4. **Keep work moving through a cold or stale index.** Track actual query readiness separately from registration. Prefer upstream index and refresh commands. Treat a seeded snapshot as a starting point, then refresh against the target worktree. Keep direct reads, literal search, editing, tests, and shell access under their existing permissions. Explain fallback briefly when CodeDB lacks an index or the needed result.

## Native search controls by provider

| Provider | What to verify on Sakti's pinned version |
| --- | --- |
| **Mistral Vibe 3.2.1** | Use the [Host command fallback](#decision-vibe-uses-a-host-command-fallback). Stock native MCP registration stays gated pending provider conformance for same-scope transport, direct declarations, and exclusive server selection. [Vibe compatibility findings](/home/eekrain/CODE/sakti-code-new/docs/research/codedb-vibe-pin-compatibility.md) |
| **Pi 0.99.0** | Use one Host-supplied extension to register the scoped MCP bridge through `registerMcpServer`, expose the core tools directly, and select the active tool set with `setActiveTools`. Start from Sakti's existing `read,bash,edit,write` allowlist. Pi already omits dedicated native search tools in this launch mode. Verify explicit extension loading through the hardened RPC launcher while user and project extension discovery stays disabled. Re-register and verify the effective tool set on resume. [Sakti Pi launch](/home/eekrain/CODE/sakti-code-new/apps/host/src/worker_execution/pi/launch.rs:381) · [Pi extension API](https://github.com/earendil-works/pi/blob/v0.99.0/packages/coding-agent/docs/extensions.md) |
| **Antigravity 1.5.29** | Check stdio registration on new and resume and capture the actual permission event for a CodeDB call. Sakti currently supplies empty server lists and rejects MCP requests through the permission bridge. Google documents eager MCP loading and an IDE MCP port. Check whether either works on this pinned path with an isolated home. Eager visibility and suppression of provider-owned search are separate capabilities. [Sakti ACP adapter](/home/eekrain/CODE/sakti-code-new/apps/host/src/worker_execution/antigravity/acp.rs:185) · [Google MCP loading](https://antigravity.google/docs/mcp/) · [Google ACP flags](https://antigravity.google/docs/ide/extensions/acp/) |
| **Codex** | Codex app-server has per-thread configuration and developer instructions. Verify the thread's MCP status and an actual CodeDB call through Sakti's event parser after start and resume. [Codex app-server protocol](https://github.com/openai/codex/blob/rust-v0.176.0/codex-rs/app-server-protocol/src/protocol/v2/thread.rs) |

Use CodeDB-first guidance on every provider that can surface the tools. Remove competing native discovery tools when the adapter can verify the effective tool list. Keep unrestricted shell behavior under Full Access. A model with that shell can still run its own search. Measure how it navigates during ordinary tasks and use that evidence to refine the prompt and tool list.

## Evidence for the first slice

Run the same symbol, call-path, and impact questions in real Pi and Vibe sessions with cold and warm indexes. Inspect the tools the model receives and compare correctness, CodeDB calls, duplicate shell searches, latency, and tool-output size. Repeat after Host restart and session resume. Cover two worktrees with distinct sentinel symbols, an out-of-scope project argument, an edit that makes the index stale, and an unavailable backend. Confirm direct reads, edits, and tests still work through each Worker. Apply the same conformance cases to Antigravity and Codex as their adapters are enabled.

The design assessment uses archived Sakti code, current adapter source, pinned upstream source, and provider documentation. Live provider conformance remains separate.

## Decision: Vibe uses a Host command fallback

Give Full Access Vibe Workers one Host-provided command for the existing CodeDB MCP toolkit, callable through Vibe's Bash tool. The command takes a tool name and structured arguments. The Host selects the Worker worktree and enforces the same tool allowlist, path checks, and local-only query policy as the Pi bridge. Keep the scanner available across calls so repeated commands can reuse a warm index when the worktree is unchanged. Short CodeDB-first instructions should name the entry point and explain when to fall back to direct reads or literal search.

The Host records actual bridge calls so the transcript can display CodeDB activity with its tool name and outcome. A reported shell command alone is insufficient evidence of a successful call. Enable the helper only for the intended Worker operation. Revoke access at operation end and reconnect on an authorized resumed operation. Keep stock Vibe MCP registration gated, preserve existing process containment and shell permissions, and retain direct MCP tools in Pi.

The prototype passes when an ordinary code navigation prompt leads a real Vibe Worker to make a successful CodeDB call without naming the command. Also check sibling worktree isolation, warm reuse, refresh after edits, unavailable-index fallback, and cleanup on cancellation. Direct model declarations for Vibe remain a separate provider conformance goal.

T3 Code uses `acp-mcp-call` to send an authenticated request to its Host MCP endpoint when native tool exposure is unavailable. It can classify the terminal call as a named tool in the transcript. [T3 ACP instructions](/tmp/t3code/packages/provider-core/src/server/orchestrationInstructions.ts:75) · [T3 MCP helper](/tmp/t3code/apps/server/src/mcp/AcpMcpStdioBridge.ts:196) · [T3 transcript handling](/tmp/t3code/packages/provider-acp/src/server/runtimeModel.ts:1320)

## Pi offline verification after integration

At Host commit `39e6158`, the published Pi 0.99.0 CLI completed real MCP calls to the Host bridge and the pinned CodeDB 0.2.5866 binary. This used a disposable linked Git worktree, the shipped Host extension and child preload, fresh private Pi homes, and a loopback model stub. The stub checked the model's actual tool declarations, issued `mcp__codedb__codedb_status`, and received a successful result from the initialized CodeDB scanner.

- Fresh launch declared four base tools and ten CodeDB tools. A disposable project extension canary did not execute.
- An unavailable test endpoint left four base tools in the actual model request and the prompt completed with one model request.
- Two independent Pi processes switched to the same session file. The first initialized the empty file and the second restored it. Both exposed all 14 tools and completed a CodeDB status call. The Pi session ID matched across processes.

The offline run exercised the real connector, the model-facing tool list, the Host's stdio bridge, and the Pi session switch. It did not exercise the Host Work Slice scheduler, production cgroup admission, paid provider requests, or native Worker enrollment. The live test on this machine remains pending because no dedicated Worker Settings test root was configured. [Pi acceptance procedure](/home/eekrain/CODE/sakti-code-new/apps/host/tests/pi_worker_fixtures/README.md)

## Pi live model verification with Kei GLM 5.3 Flash

The pinned Pi 0.99.0 CLI used the configured `kei/glm-5.3-flash` model, the shipped Host extension and child preload, the real Host CodeDB bridge, and the verified CodeDB 0.2.5866 binary. The test used a disposable linked worktree and private Pi homes. The authorized provider configuration was copied into owner-only temporary files and removed after each process exited.

| Turn | Actual tools | Result |
| --- | --- | --- |
| Ordinary navigation prompt | `codedb_search` | Correct function identifier from the worktree. |
| Ordinary follow-up after a worktree edit and Pi process restart | Bash | Correct renamed identifier. The Pi session ID was preserved and the extension activated all 14 tools. |
| Second restored turn requesting CodeDB explicitly | `codedb_search`, Bash | CodeDB returned successfully and GLM reported the correct renamed identifier. The Pi session ID was preserved again. |

This verifies live CodeDB calls and availability across Pi process restarts. In this sample GLM used CodeDB on the first ordinary turn and Bash on the resumed ordinary turn. These runs used the real Pi connector outside Sakti's production Worker launcher.

After adding configured model import, a disposable production Host advertised `kei/glm-5.3-flash`, installed Pi ACP 0.0.36, and dispatched a Full Access Work Slice through its normal Worker adapter under systemd containment. The accepted worktree was seeded before dispatch. With the real CodeDB pin installed, the scoped scanner started and the Worker returned the exact fixture function identifier. Imported models have no managed credential-generation proof for production native resume. [Model import](/home/eekrain/CODE/sakti-code-new/docs/development.md#use-a-configured-pi-model-in-a-work-slice)
