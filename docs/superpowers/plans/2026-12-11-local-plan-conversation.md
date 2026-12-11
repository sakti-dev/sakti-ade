# Local Plan conversation implementation plan

**Status.** Approved for Dot implementation.

**Goal.** Open global Plan with zero Projects, send a real Vibe ACP message, reopen the Client during the turn, and continue the same conversation after a Host restart.

**Architecture.** The headless Rust Host owns a single durable Plan conversation in SQLite. The Native Shell TSX Client reads HTTP snapshots and polls while a turn is active. The Host starts a fresh Vibe ACP session for each turn and supplies prior completed exchanges as context. This gives the Client and Vibe the same source of history and keeps an interrupted Vibe session out of future prompts.

**Stack.** Rust 2024, Axum 0.8, Tokio, Serde, SQLite, Vibe ACP v1 provisioned with `uv`, and NSH 0.9.0 TSX. [Vibe ACP setup](https://github.com/mistralai/mistral-vibe/blob/v3.2.1/docs/acp-setup.md) · [ACP v1 session setup](https://agentclientprotocol.com/protocol/v1/session-setup) · [ACP v1 prompt turn](https://agentclientprotocol.com/protocol/v1/prompt-turn)

## Product direction

Plan belongs to the Host. You can open it, load its history, and send a message even when zero Projects are registered. Its storage, HTTP contract, and Client entry carry no Project ID or repository root. The empty ACP working directory is specific to this milestone, before Plan gains scoped repository tools.

In the next wave, the same Plan conversation can help register Projects, explore the relevant repositories, and propose one Mission covering several Projects when they share a specification and acceptance check. The user approves the proposed scope together. Plan passes the brief and findings to the Mission, where one Leader runs **Specify** against one shared specification and dependency graph. Each participating repository gets its own worktree and merge outcome, and each Work Slice that writes code targets one Project. [Product model](../../architecture/product-model.md) · [Global Plan and Mission scope](../../adr/0006-global-plan-and-project-missions.md)

## Client–Host contract

Use the existing loopback origin and keep `GET /v1/health` at `protocol_version: 1`. All Plan responses use JSON and `Cache-Control: no-store`. Plan is the one global conversation for this Host data directory.

| Request | Result |
| --- | --- |
| `GET /v1/plan` | `200` with `{ "turns": [...] }`. Return `{"turns":[]}` on a fresh Host. Turns are oldest first, in durable submission order. |
| `POST /v1/plan/turns` with `{ "request_id": "<uuid-v4>", "text": "<message>" }` | `202` with the accepted `PlanTurn`, after durable insertion. The response describes the accepted `running` turn. Execution belongs to the Host once it accepts the request. |
| Repeat that POST with the same ID and exact text | `200` with that turn's current state, even if a newer turn is running. The Host does not start another ACP prompt. |
| Reuse an ID with different text, or submit a different ID while a turn is running | `409` with `{ "code": "request_id_conflict" }` or `{ "code": "turn_in_progress" }`. |
| Invalid or oversized submission | `400` with `{ "code": "invalid_request" }` for malformed or non-JSON requests, invalid IDs, and whitespace-only text. `413` with `{ "code": "request_too_large" }` for text over 8 KiB UTF-8 or a JSON body over 64 KiB. Preserve accepted text verbatim. |
| Store could not complete the request | `503` with `{ "code": "store_unavailable" }`. |

A `PlanTurn` has `request_id`, `status`, `user_text`, `assistant_text`, and `error_code`. `status` is `running`, `completed`, `failed`, or `interrupted`. The assistant text starts as `""` and grows as chunks are committed. `error_code` is always present, `null` for `running` and `completed`, and one of `harness_unavailable`, `harness_auth_required`, `harness_failed`, `harness_timeout`, `reply_too_large`, or `host_interrupted` for a terminal failure. `host_interrupted` belongs only to `interrupted`.

```json
{
  "turns": [
    {
      "request_id": "eb03fdb1-9449-4e94-8808-21b6725767ad",
      "status": "completed",
      "user_text": "Call the draft Cedar.",
      "assistant_text": "I'll call the draft Cedar.",
      "error_code": null
    }
  ]
}
```

Serve the whole conversation snapshot for this local milestone. A 500 ms poll while `running` is sufficient for text updates. A new Client fetches the snapshot after checking health. Polling follows Host state and a Client disconnect has no effect on execution. Server-sent events and a replay cursor can be evaluated when history size or remote transport requires them.

## Work packages

### 1. Publish the shared contract

- Add `crates/protocol/src/plan.rs` with `PLAN_PATH`, `PLAN_TURNS_PATH`, `PlanSnapshot`, `PlanTurn`, `SubmitPlanTurn`, `PlanTurnStatus`, `PlanTurnErrorCode`, and the typed HTTP error response. Export the wire types from `crates/protocol/src/lib.rs`. Keep runtime, SQLite, and ACP code in the Host.
- Add `crates/protocol/tests/plan_wire.rs` for exact field names, status and error strings, nullable `error_code`, and empty and populated snapshots. Record the accepted contract in `docs/architecture/protocol.md`.

### 2. Build the Host store and turn lifecycle

- Extend `apps/host/src/config.rs`, `apps/host/src/main.rs`, and `apps/host/src/http.rs`; add `apps/host/src/plan/mod.rs` and `apps/host/src/plan/store.rs`. Honor `SAKTI_HOST_DATA_DIR`. Default on Linux to `$XDG_DATA_HOME/sakti-code` when `XDG_DATA_HOME` is absolute, otherwise `$HOME/.local/share/sakti-code`. Store `host.sqlite3`, the process lock, a dedicated `vibe-home/`, and a separate empty `plan-cwd/` there. Leave the Electron archive and its data alone.
- Take an exclusive process lock for the data directory before opening the store and hold it through shutdown. Apply the initial schema before announcing `host_started`. Keep one ordered row per turn with a unique request ID and enforce one running row with a partial unique index. In one write transaction, check a repeated ID before checking for an active turn, then persist a new turn before starting ACP. Keep SQLite calls off Tokio worker threads and keep database transactions out of network waits.
- Commit assistant chunks in arrival order and persist the final text and terminal state before exposing completion. After a Host restart, change any leftover `running` row to `interrupted`, keep its partial text, and allow the next submission. Preserve failed and interrupted rows in history and carry only completed rows into later model context. Shutdown terminates and reaps the active child. Never replay a submission as a side effect of recovering the store.
- Update `apps/host/Cargo.toml` and, where dependency declarations are shared, root `Cargo.toml`. Use `rusqlite` with bundled SQLite and the needed Tokio process, I/O, and time features. The local integrator resolves and verifies the root `Cargo.lock` after applying the patch. Document storage in `docs/architecture/data.md`.

### 3. Run real Vibe ACP turns

- Carry forward the archive's managed Python install pattern. The `uvx` distribution in `old:packages/server/src/harness/harness-installer.ts` uses `uv venv`, installs an exact package version with `uv pip install`, then launches the installed executable directly. For this slice, use one fixed provider entry, `mistral-vibe==3.2.1`, installed at `<data-dir>/harnesses/mistral-vibe/3.2.1/.venv/`. Add `pkgs.uv` to the existing `flake.nix` dev shell and document the explicit provisioning commands in `docs/development.md`. The Host does not install packages while serving turns. Registry downloads, distribution selection, and installer UI can follow with additional providers.
- Add `apps/host/src/plan/vibe.rs`. Launch the exact `.venv/bin/vibe-acp` directly without a shell and report a missing executable as `harness_unavailable`. Use an explicit absolute `SAKTI_VIBE_ACP_BIN` override for the fake ACP fixture or a compatible local binary. Resolve no implicit `PATH` fallback. Use `plan-cwd/` as the process and session working directory and set the child's `VIBE_HOME` to the separate `vibe-home/`. Configure the dedicated profile with `disabled_tools = ["*"]`, `enable_connectors = false`, and `enable_mcp = false`. Run `--setup` with the managed executable and the same `VIBE_HOME`. Report required provider setup with a typed error.
- Use ACP v1 over stdio JSON-RPC. Send `initialize`, then `session/new` with an absolute `cwd` and `mcpServers: []`, then `session/prompt`. Only text `agent_message_chunk` updates for the active session append to the reply. Answer a permission request with `cancelled`, reject unsupported ACP requests with a JSON-RPC error, and ignore unrelated notifications. Accept a nonblank reply with stop reason `end_turn` as completion. Map other stop reasons, invalid or oversized ACP frames, process errors, and empty replies to terminal failures. Limit ACP input frames to 1 MiB, accumulated reply text to 32 KiB, initialization and session setup to 15 seconds each, and the prompt to 180 seconds. Shut down and reap the child on every terminal path. Emit structured diagnostics with the request ID and error class. Keep prompts, replies, raw provider errors, and credentials out of Host logs and public errors. [ACP v1 transports](https://agentclientprotocol.com/protocol/v1/transports) · [ACP v1 tool calls](https://agentclientprotocol.com/protocol/v1/tool-calls)
- For a follow-up, take up to 64 KiB of prior user and assistant text from the most recent complete exchanges, preserving order and whole pairs. Select the newest contiguous suffix within that budget. Serialize the selected pairs as role-labeled JSON and pass them as prior conversation context, with the new user message as a separate final text block. The transcript stores every turn. Past failed or interrupted prompts, partial assistant replies from those turns, and Vibe's provider-local session history stay out of context. The scope is text continuity across restarts, with no context summarization or provider session resumption.

### 4. Build the NSH Client against the contract

- Modify `apps/client/App.tsx`, `apps/client/src/host-connection.ts`, and `apps/client/nsh.json`. Add `apps/client/src/plan-api.ts` and `apps/client/src/PlanScreen.tsx`. Share the existing loopback origin across the connection probe and Plan requests. Grant `GET /v1/plan` and `POST /v1/plan/turns` by exact path and method. Leave the health response and connection states usable if the Host is absent or incompatible.
- Open directly into **Plan** after the health check. Show the transcript, a text composer and **Send**, progress while waiting, and an actionable failure state. Use the NSH TSX and design guides and record the screen's motion inventory in `DESIGN.md` as part of the Client change. Gate submission on nonblank text, a usable connection, and no pending or running turn.
- Generate the request ID with `crypto.randomUUID()`. Keep the draft and ID on an ambiguous network failure. Fetch the snapshot before retrying and only reuse the ID with the original text. Refresh on a conflict. Clean up requests and the poll timer on unmount, reject stale responses, and back off on connection errors while polling a running turn. Keep the last visible transcript during reconnect. Automatically fetching history never submits a prompt.
- Extend `apps/client/App.test.tsx` to cover opening with empty history, sending, seeing progressively updated text, reopening against an active or completed turn, resubmitting with the same ID after a lost response, and recovering after a connection error. Preserve the health and compatibility tests.

### 5. Verify the slice locally

- Add `scripts/smoke-plan.sh` and `apps/host/tests/fixtures/fake-vibe-acp.sh`. The script runs without credentials against an isolated temporary directory and OS-assigned loopback port. Use the existing Host smoke script's startup log lookup and cleanup. The fixture sends delayed chunks and checks the actual follow-up prompt for the two prior roles and the new message. Exercise duplicate POSTs, overlapping sends, a killed ACP child, a second Host on the same data directory, and a Host restart with one unfinished turn. Assert that interrupted text remains readable and only completed history is supplied to the next prompt. Keep the existing health smoke check.
- Build against the accepted contract before joining Host and Client work. Dot returns the patch and its static handoff. The local integrator applies it, resolves dependencies, runs the checks, and compares the native app with the acceptance steps below.

## Local verification commands

Run these inside `nix develop`, with NSH 0.9.0 available on `PATH`. Following a manifest change, first run `cargo check -p sakti-host` to resolve the new dependencies and inspect the `Cargo.lock` diff.

```sh
forge build --locked -p sakti-host
forge test --fast --locked -p sakti-host
cargo-fmt fmt --all -- --check
cargo-clippy clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
scripts/smoke-host.sh
scripts/smoke-plan.sh
nsh check apps/client
nsh test apps/client
```

For native acceptance, use a fresh data directory and provision the pinned executable inside it. Use the same data directory after restart.

```sh
export SAKTI_HOST_DATA_DIR="$(mktemp -d)"
vibe_venv="$SAKTI_HOST_DATA_DIR/harnesses/mistral-vibe/3.2.1/.venv"
uv venv --python 3.12 "$vibe_venv"
uv pip install --python "$vibe_venv/bin/python" 'mistral-vibe==3.2.1'
VIBE_HOME="$SAKTI_HOST_DATA_DIR/vibe-home" "$vibe_venv/bin/vibe-acp" --setup
```

Verify a v1 `initialize` response from this executable before using it for live acceptance. The machine's Nix-profile Vibe 3.2.1 prints its version but exits on ACP startup. It loads `agent-client-protocol` 0.10.1 and cannot import `AcpMcpServer`. Upstream Vibe 3.2.1 pins the Python package to 1.0.0. [Upstream Vibe dependency pin](https://github.com/mistralai/mistral-vibe/blob/v3.2.1/pyproject.toml#L29-L32)

Start `cargo run --locked -p sakti-host` at the default address. Open `nsh run apps/client --target linux`.

1. With zero Projects, send a prompt containing a distinctive label. Close the Client while the turn is running. Reopen it and confirm the same message and completed answer appear once.
2. Stop and restart the Host with the same data directory. Reopen the Client to confirm the complete exchange is available. Ask for the label without naming it. Verify a real Vibe reply uses the earlier message and that both exchanges appear in order.
3. Repeat with the fake ACP fixture to check timing, replay contents, and interruption deterministically. Review the running native screen in light and dark and check keyboard send and connection feedback.

## Scope boundary

This milestone has one global conversation and one active turn. Project registration and exploration, Missions, tool approval UI, harness switching, turn cancellation and automatic retries, external listeners, remote Runner, and Android packaging remain outside this patch. Keep the NSH version and the existing health contract intact.
