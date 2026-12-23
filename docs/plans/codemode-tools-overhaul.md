# Code Mode Tools & Ergonomics Overhaul Plan

Status: Completed and verified across all 5 phases. Grounded in [codemode-agent-tool-tutorials.md](../research/codemode-agent-tool-tutorials.md), [native-runtime-tool-filtering.md](../research/native-runtime-tool-filtering.md), [codedb-vs-workspace-tools.md](../research/codedb-vs-workspace-tools.md), and [codedb-turn-readiness.md](codedb-turn-readiness.md).

## Goals & Guiding Principles

1. **Make the Code Mode JavaScript surface natural and low-ceremony.** Expose everyday workspace, shell, and web calls as bare top-level async functions (`read`, `edit`, `hashline_edit`, `apply_patch`, `write`, `ls`, `find`, `grep`, `bash`, `web_fetch`), group workflow/domain calls into dotted namespaces (`codedb.*`, `project.*`, `mission.*`, `work_slice.*`, etc.) that match `api(...)` discovery verbatim, and put a compact grant-derived catalog directly in the outer `sakti_codemode` tool description.
2. **Port battle-tested Rust implementations and their test suites instead of rewriting from scratch.** All three new engines already exist as mature Rust crates in the local reference repositories:
   - **`apply_patch`** → port from `/tmp/codex` (`ad29dc197a`, `codex-rs/apply-patch`, **95 Rust tests + 25 scenario fixtures**).
   - **Anchored `read` + `hashline_edit`** → port from `/tmp/oh-my-pi` (`d2bc257862`, `crates/edit`, **228 Rust hashline tests**).
   - **`web_fetch`** → port from `/tmp/oh-my-pi` (`d2bc257862`, sans-I/O `crates/web`, **453 Rust tests** + `packages/coding-agent/src/web/{read.ts,http-session.ts}` transport behaviors and `fetch-*.test.ts` cases).
3. **Eliminate overlapping and legacy surfaces cleanly.** Remove the 4 colliding CodeDB tools (`codedb_list_dir`, `codedb_read`, `codedb_search`, `codedb_status`), remove the flat `tools.*` prefix (keeping only SQLite historical receipt rendering compatible in the Client), and once sandboxed Bash gains a private read-only Git view and covers all editing roles, remove all 5 dedicated `git_*` tools plus `move` and `rm`.
4. **Preserve every Host security boundary.** Every ported tool executes inside Sakti's `PathPolicy`, `FileLockMap`, `core_write_guard`, `ApprovalBroker` / `PermissionMode`, `ProcessTree::required_scope`, SSRF/network guardrails, and CodeDB generation invalidation.

---

## Upstream Porting Inventory (Exact Reference Sources)

| Feature | Reference Repo & Commit | Source Modules to Port | Test Suites & Fixtures to Port | Sakti Target & Adaptation |
| --- | --- | --- | --- | --- |
| **`apply_patch`** | `/tmp/codex` @ `ad29dc197a` | `codex-rs/apply-patch/src/{parser.rs, seek_sequence.rs, file_update.rs, text_file.rs, lib.rs}` | `tests/all.rs`, `tests/suite/{scenarios.rs, no_follow.rs, tool.rs}`, `tests/fixtures/scenarios/001_add_file`..`024_preserves_mixed_line_endings`, inline unit tests in `parser.rs`, `seek_sequence.rs`, `file_update_tests.rs` (**95 tests**) | New workspace crate `crates/apply-patch` (or `apps/host/src/toolkits/workspace/apply_patch/`). Replace `codex_exec_server::ExecutorFileSystem` + `PathUri` with a thin `PatchFs` trait backed by Sakti's `PathPolicy`, `FileLockMap`, `O_NOFOLLOW` FD traversal, atomic `fs::persist`, and `ApprovalBroker`. Drop `standalone_executable.rs`, `invocation.rs` (tree-sitter-bash heredoc CLI wrapper), and `streaming_parser.rs` (not needed for Code Mode JSON call). |
| **Anchored `read` + `hashline_edit`** | `/tmp/oh-my-pi` @ `d2bc257862` | `crates/edit/src/{store.rs, text.rs, scan.rs, error.rs}` and `crates/edit/src/modes/hashline/{format.rs, types.rs, tokenizer.rs, input.rs, parser.rs, prefixes.rs, apply.rs, messages.rs, mismatch.rs, recovery.rs, patcher.rs}`; prompt/grammar reference: `crates/edit/prompts/hashline.md`, `crates/edit/grammars/hashline.lark` | `crates/edit/tests/{hashline_parse.rs, hashline_apply.rs, hashline_patcher.rs, hashline_parity.rs}` + inline unit tests (**228 tests**; port all line-range/gap/cut/stale-tag/CRLF/BOM/no-op tests verbatim; defer `omp-ast` `PUT N*:` block and `@register` tests to v2) | New workspace crate `crates/hashline-edit` (uses `xxhash-rust` for 4-hex snapshot tags; bridges the 2 `omp_diff` calls in `patcher.rs`/`recovery.rs` via Sakti's existing `similar` crate or minimal `omp-diff` port; drops `omp-ast`, `notebook.rs`, `stream_json.rs` in v1). Wire snapshot store per Host conversation/turn, emit `[path#TAG]` + `N:line` by default in `scan::read` for mutable write-capable worktree files, and commit writes through `PathPolicy` + `FileLockMap` + `fs::persist`. |
| **`web_fetch`** | `/tmp/oh-my-pi` @ `d2bc257862` | Sans-I/O Rust crate `crates/web/src/{decode.rs, dom.rs, embedded.rs, entities.rs, facts.rs, feed.rs, lib.rs, reader.rs, render.rs, select/*, sniff.rs, strategy.rs, wall.rs, write/*, sites/*}` (zero internal `omp-*` deps!). Transport reference: `packages/coding-agent/src/web/{read.ts, http-session.ts}` and `packages/coding-agent/src/tools/fetch.ts` | Inline `mod tests` across `crates/web/src/**` (**453 Rust tests**, excluding browser/remote-only paths) + transport/status/redirect/Retry-After scenarios ported from `packages/coding-agent/test/tools/fetch-{http-status, raw-mode, user-agent-retry, markup-tokens, alternates, binary-dispatch, url-selectors}.test.ts` | New workspace crate `crates/web-reader` (pure sans-I/O port of `omp-web`, with `browser: false` and `remote: []`) + Rust HTTP transport in `apps/host/src/toolkits/workspace/web_fetch.rs` built on Sakti's `reqwest` (`rustls-tls`) with strict SSRF/DNS-rebinding protection, redirect re-validation, bounded body/timeout, and separate role permission policy. |

---

## Dependency Graph Across Phases

```mermaid
flowchart TD
    P1["Phase 1: Code Mode API Surface, Dotted Groups, Compact Outer Catalog & CodeDB Collision Removal"]
    P2A["Phase 2A: Port apply_patch from /tmp/codex"]
    P2B["Phase 2B: Port Anchored read + hashline_edit from /tmp/oh-my-pi"]
    P3["Phase 3: Port Host web_fetch from /tmp/oh-my-pi"]
    P4A["Phase 4A: Private Read-Only Git View in Bubblewrap bash"]
    P4B["Phase 4B: Enable Bash for Specify & Onboarding + Verify/Captain Git Evidence"]
    P4C["Phase 4C: Remove 5 Dedicated git_* Tools + move & rm"]
    P5["Phase 5: Build Leader Worker-Takeover Operation & Prompt Alignment"]

    P1 --> P2A
    P1 --> P2B
    P1 --> P3
    P1 --> P4A
    P4A --> P4B
    P2A --> P4C
    P4B --> P4C
    P1 --> P5
    P4C --> P5
```

> **Parallelism note:** Once **Phase 1** lands, **Phase 2A** (`apply_patch`), **Phase 2B** (`hashline_edit` + anchored `read`), **Phase 3** (`web_fetch`), and **Phase 4A** (Bubblewrap private RO Git view) touch largely disjoint crates/modules and can be implemented in parallel (or split into independent Dot slices).

---

## Phase 1: Code Mode API Surface, Grouped Namespaces, Compact Outer Catalog & CodeDB Collision Removal

### Scope & Decisions
1. **Bare globals + dotted namespace objects in the QuickJS VM (`prelude.js`):**
   - Replace the single flat `tools` proxy with:
     - **Bare frozen top-level async functions** for everyday workspace/command tools (`read`, `edit`, `write`, `move`, `rm`, `ls`, `find`, `grep`, `bash` — with `hashline_edit`, `apply_patch`, `web_fetch` joining in Phases 2–3 and `move`/`rm` removed in Phase 4).
     - **Frozen dotted namespace objects** for grouped Host bindings (`codedb`, `project`, `mission`, `skill`, `subagent`, `onboarding`, `specify`, `build`, `orchestration`, `worker`, `work_slice`, `script`, `verify`, `assessment`, plus any `mcp_*` additive namespaces).
     - Each namespace object is wrapped in a `Proxy` that gives typo suggestions via `near()` on unknown members (`Unknown tool "codedb.serch". Did you mean: codedb.symbol? Call api("codedb")...`).
   - Do **not** retain the legacy `tools.*` alias (no legacy baggage); update all internal Sakti code, prompts, and tests cleanly.
   - Update `CatalogMeta` in `crates/codemode-helper/src/ipc.rs` so Host sends explicit bare tool names and grouped namespace bindings (`bare_tools: Vec<String>`, `groups: BTreeMap<String, Vec<String>>`, or structured entries with canonical qualified names). IPC `HelperToHost::ToolCall.name` uses the canonical name (`read`, `codedb.explain`, `project.list`, etc.).
2. **Dynamic compact outer `sakti_codemode` tool description:**
   - Change `port::descriptor()` and `apps/host/src/toolkits/schema.rs` so the outer `sakti_codemode` tool description is generated dynamically from the active `CodemodePortConfig` (actual role + domain grant + CodeDB scope).
   - Format stays compact and scannable:
     - One-line JS runtime contract (`code`, `label?`, `timeout_ms?`, `max_output_tokens?`, `api()`, `text()`, `store()`/`load()`, `exit()`).
     - Exact bare functions callable this turn (e.g., `Tools: read, edit, write, ls, find, grep, bash.`).
     - Exact groups callable this turn (e.g., `Groups: codedb, project, mission, skill, subagent.`).
     - Discovery hint (`Call api("group") or api("name") for signatures, rules, and examples.`).
   - Full parameter schemas, guidelines, and worked examples stay inside `api(...)` so the outer prompt stays lean.
3. **Remove the 4 colliding CodeDB tools completely:**
   - Delete `codedb_list_dir`, `codedb_read`, `codedb_search`, and `codedb_status` from `apps/host/src/toolkits/codedb/binding.rs` (agent declarations & dispatch) and remove the temporary band-aid filter loop in `apps/host/src/toolkits/codemode/port.rs:45-52`.
   - Keep `codedb_status` / readiness probing strictly internal to the Host (`apps/host/src/toolkits/codedb/{backend.rs, turns.rs}`).
   - Rename the 6 retained CodeDB tools to canonical dotted names: `codedb.context`, `codedb.explain`, `codedb.callpath`, `codedb.symbol`, `codedb.callers`, `codedb.outline` (translating back to upstream MCP wire names `codedb_*` inside `toolkits/codedb/binding.rs`).
4. **Canonicalize all domain tool names and tutorials across every `DomainDispatcher`:**
   - Map all role bindings to the exact 48-name taxonomy agreed in [codemode-agent-tool-tutorials.md](../research/codemode-agent-tool-tutorials.md):
     - `project.{list, open, register, init, clone}` (`apps/host/src/plan/codemode.rs`)
     - `mission.{list, get, propose}` (`apps/host/src/plan/codemode.rs`)
     - `skill.read` (Captain, Onboarding, Leader, Verify)
     - `subagent.run` (Captain, Onboarding, Leader)
     - `onboarding.{commit_existing_changes, ready}` (`apps/host/src/projects/onboarding/codemode.rs`)
     - `specify.{propose_references, propose}` (`apps/host/src/missions/specify/bindings.rs`)
     - `build.{request_approval, retry_preparation}` (`apps/host/src/missions/specify/bindings.rs`)
     - `orchestration.{launch, status}` (`apps/host/src/missions/specify/bindings.rs`)
     - `worker.{message, update_todos, message_leader, complete}` (`apps/host/src/missions/specify/bindings.rs`, `apps/host/src/workers/codemode.rs`)
     - `work_slice.{manage, propose_rework, report_scope_hold, propose_adjustment}` (`apps/host/src/missions/specify/bindings.rs`)
     - `script.manage` (`apps/host/src/toolkits/codemode/catalog.rs`, `apps/host/src/missions/specify/bindings.rs`, `apps/host/src/workers/codemode.rs`)
     - `verify.submit_verdict` (`apps/host/src/missions/verify/codemode.rs`)
     - `assessment.{submit_merge_candidate, submit_worker_recovery_advice}` (`apps/host/src/toolkits/codemode/assessment.rs`)
   - Update `supervisor.rs` domain-name validation (allow single `.` in `<group>.<member>` with strict ASCII lowercase/underscore segments, no reserved JS properties like `prototype`/`constructor`/`then`, no collision with bare globals or JS built-ins).
   - Update `supervisor.rs` `ToolKind` mapping and `apps/client/src/domains/chat/parts/activity-icons.ts` so both new canonical dotted names and already-persisted legacy SQLite receipts render with proper icons/labels.
   - Update `declarations.rs` (`ToolDoc::signature`, `handle_api_call`, `render_prompt_instructions`) so `api("codedb")`, `api("codedb.explain")`, and `api({ query })` display verbatim callable syntax (e.g., `await codedb.explain({...})` and `await read({...})`), including the compact tutorials and recovery hints from [codemode-agent-tool-tutorials.md](../research/codemode-agent-tool-tutorials.md).

### Primary Files
- `crates/codemode-helper/src/{ipc.rs, prelude.js, vm.rs, runtime.rs}`
- `apps/host/src/toolkits/codemode/{declarations.rs, catalog.rs, mod.rs, port.rs, roles.rs, supervisor.rs, approvals.rs, assessment.rs, tests.rs}`
- `apps/host/src/toolkits/codedb/{binding.rs, schema.rs}`
- `apps/host/src/toolkits/schema.rs`
- `apps/host/src/plan/codemode.rs`
- `apps/host/src/projects/onboarding/codemode.rs`
- `apps/host/src/missions/specify/bindings.rs`
- `apps/host/src/missions/verify/codemode.rs`
- `apps/host/src/workers/codemode.rs`
- `apps/client/src/domains/chat/parts/activity-icons.ts`

### Verification & Exit Criteria
- Helper unit tests verify bare globals, frozen namespace proxies, typo suggestions, and rejection of global prototype/builtin clobbering (`forge test --fast --locked -p sakti-codemode-helper`).
- Host tests verify:
  - `descriptor()` dynamically reflects each role's actual grant (Captain vs BuildWorker vs Verify vs Assessment vs SubagentGeneral).
  - `codedb_list_dir`, `codedb_read`, `codedb_search`, `codedb_status` are absent from `api()`, `api({query})`, and rejected if invoked over IPC.
  - Every `DomainDispatcher` round-trips its canonical dotted names through the real `sakti-codemode-helper` binary.
  - Existing client timeline/icon tests pass (`nix develop -c nsh check apps/client && nix develop -c nsh test apps/client`) for both legacy and dotted names.

---

## Phase 2: Editing Stack — Anchored `read` + `hashline_edit` & `apply_patch`

This phase splits cleanly into two parallelizable engine ports (**2A** and **2B**) plus shared guidance (**2C**). Both engines share Sakti's `PathPolicy`, `FileLockMap`, `core_write_guard`, `ApprovalBroker`, atomic `fs::persist`, and CodeDB generation invalidation.

### Track 2A: Port `apply_patch` from `/tmp/codex` (`ad29dc197a`)

#### What to Port Directly
Create workspace crate `crates/apply-patch` (pure Rust, minimal dependencies: `thiserror`, `similar`) porting:
- `/tmp/codex/codex-rs/apply-patch/src/parser.rs` → `Hunk`, `UpdateFileChunk`, `ParseError`, `parse_patch` (including lenient marker whitespace handling and `*** End of File`).
- `/tmp/codex/codex-rs/apply-patch/src/seek_sequence.rs` → 4-tier matcher (exact → `trim_end` → `trim` → Unicode punctuation normalization) + EOF anchoring.
- `/tmp/codex/codex-rs/apply-patch/src/file_update.rs` & `text_file.rs` → `derive_new_contents_from_chunks`, CRLF and mixed line-ending preservation, unified diff formatting.
- Abstract filesystem I/O behind a clean trait (`PatchFs`: `read_text`, `write_atomic`, `delete_file`, `move_file`, `metadata_no_follow`) rather than pulling in `codex-exec-server` or `codex-utils-path-uri`.

#### Sakti Integration (`apps/host/src/toolkits/workspace/`)
- Implement `SaktiPatchFs` backed by `PathPolicy`:
  - Parse patch first (`parse_patch`), collect **every** source and move-destination path across all hunks, validate every path with `policy.resolve_write` / `policy.resolve_entry` **before any filesystem mutation**, and acquire sorted per-path locks in `FileLockMap::acquire` (deadlock-free multi-file locking).
  - Enforce symlink non-following (`O_NOFOLLOW`, `open_object`) and `.git` / protected metadata denial on every hunk.
  - Persist updates/adds atomically via `fs::persist` (temp file in pinned parent FD + permission preservation).
  - Register `"apply_patch"` in `catalog.rs`, `roles.rs` (`allow_write_tools`), `approvals::mutation`, and CodeDB post-write invalidation.
  - Return structured output: `{ added: string[], modified: string[], deleted: string[], diff: string, truncated: boolean }`.

#### Test Suite to Port
- Port all unit tests from `parser.rs`, `seek_sequence.rs`, `file_update_tests.rs`.
- Port all **25 scenario fixture directories** (`tests/fixtures/scenarios/001_add_file` through `024_preserves_mixed_line_endings`) and the runner from `tests/suite/scenarios.rs`.
- Port `tests/suite/no_follow.rs` (verifying symlink targets are never traversed or overwritten) adapted to `SaktiPatchFs` / `PathPolicy`.
- Add Host Code Mode tests covering: `PermissionMode::{AskForApproval, AcceptEdits, FullAccess}`, path-escape rejection (`.git`, `..`, external paths, multi-project isolation), partial-patch failure reporting, and CodeDB generation invalidation.

### Track 2B: Port Anchored `read` + `hashline_edit` from `/tmp/oh-my-pi` (`d2bc257862`)

#### What to Port Directly
Create workspace crate `crates/hashline-edit` (dependencies: `xxhash-rust`, `thiserror`, `similar`) porting the pure-Rust core from `/tmp/oh-my-pi/crates/edit/`:
- `src/text.rs` → BOM and CRLF detection/normalization/restoration.
- `src/store.rs` → 4-hex `xxhash-rust` snapshot tag (`file_hash`), bounded per-conversation LRU `EditStore` (`Snapshot`, issued tags, seen-line tracking, repeated no-op detection).
- `src/modes/hashline/{format.rs, types.rs, tokenizer.rs, input.rs, parser.rs, prefixes.rs, apply.rs, messages.rs, mismatch.rs, recovery.rs, patcher.rs}`.
  - Bridge the two `omp_diff` calls (`patcher.rs:285`, `recovery.rs:82`) with either a tiny ported `diff` helper or `similar` so error/context formatting stays faithful.
  - **v1 scope (matches agreed contract):** Single-file `[path#TAG]` header, `PUT N.=M:`, `PUT <N:`, `PUT >N:`, `CUT N.=M`, `+` literal payload rows; reject stale tags with current `[path#CURRENT_TAG]` context lines and reject no-op edits cleanly.
  - **Explicitly deferred to v2 (avoiding `omp-ast` / tree-sitter bloat in v1):** `PUT N*:` / `CUT N*` syntax-block ops (`block.rs`, `syntax.rs`), named `@register` clipboard pastes across calls, notebook JSON editing (`notebook.rs`), and streaming preview deltas (`stream_json.rs`). If an agent attempts `PUT N*:` in v1, return a crisp error guiding it to explicit `PUT N.=M:` line ranges.

#### Sakti Integration (`apps/host/src/toolkits/workspace/` & `codemode/`)
- **Anchored `read` (`apps/host/src/toolkits/workspace/scan.rs`):**
  - Extend `read` schema with optional `format?: "anchored" | "raw"`.
  - Default behavior:
    - When `capabilities(policy.role).allow_write_tools` AND the resolved target is a mutable `WorktreeFile` (not `ExternalPath`, not `PinnedCommit`, not binary) AND `format != Some("raw")`: compute the 4-hex snapshot tag over the normalized file text, record the snapshot and displayed line range in the turn/conversation `EditStore`, and return `tag` + `anchored_content` (`[path#TAG]\n1:...\n2:...`) alongside plain `content` (keeping existing fields `path`, `content`, `start_line`, `end_line`, `total_lines`, `truncated`).
    - For read-only roles (`Captain`, `LeaderDone`, `Verify`, `SubagentExplore`), `ExternalPath`, `PinnedCommit`, binary files, or `format: "raw"`: omit `tag`/`anchored_content` and return plain `content`.
- **`hashline_edit` (`apps/host/src/toolkits/workspace/fs.rs` & `codemode/`):**
  - Input schema: `{ project?: string, input: string }` (single-file `[path#TAG]` header + ops).
  - Pre-parse header path, resolve through `policy.resolve_write`, lock in `FileLockMap`, validate snapshot tag against the live file on disk (rejecting stale tags with fresh `[path#CURRENT_TAG]` and numbered lines around the target), apply ops, restore original BOM/CRLF, write atomically via `fs::persist`, update `EditStore` with the new snapshot, invalidate CodeDB generation, and return `{ path, tag, first_changed_line, edits_applied, diff, updated_excerpt }`.
  - Register `"hashline_edit"` in `catalog.rs`, `roles.rs` (`allow_write_tools`), and `approvals::mutation`.

#### Test Suite to Port
- Port every applicable test from `/tmp/oh-my-pi/crates/edit/tests/{hashline_parse.rs, hashline_apply.rs, hashline_patcher.rs, hashline_parity.rs}` and inline `src/modes/hashline/` unit tests (covering range replacement, `<1` BOF / `>$` EOF / `<N` / `>N` gap inserts, `CUT N.=M`, `+` escaping for literal `++`/`+-`, stale-tag mismatch recovery, unseen-line guard, CRLF/BOM preservation, no-op loop escalation, malformed headers).
- Keep a clear manifest in the test module noting which tests from the 228 upstream tests are intentionally omitted until v2 (`omp-ast` block ops, `@reg` clipboard, multi-file sections).
- Add Sakti Host tests verifying: anchored `read` default for write-capable roles vs plain `read` for read-only/pinned/external/binary reads, `read` → `hashline_edit` → chained `hashline_edit` using returned `tag`, external file modification causing stale-tag rejection with fresh context, `PermissionMode` approval gating, and CodeDB invalidation.

### Track 2C: Tiered Editing Guidance & Tool Tutorials
- Add the agreed tiered guidance consistently across `hashline_edit`, `apply_patch`, and `edit` tutorials in `catalog.rs`:
  > Try `hashline_edit` first when `read` returns anchors. If the snapshot is stale, reread the relevant lines and retry once. If anchors are unavailable or you are still struggling with the format, prefer `apply_patch` if you are an OpenAI model. Otherwise, prefer `edit` for exact text replacement.
- Update `roles.rs` `hot_inline_tools` / compact outer catalog so write-capable roles expose `read`, `hashline_edit`, `apply_patch`, `edit`, `write`, `ls`, `find`, `grep`, `bash`.

### Verification & Exit Criteria
- `forge test --fast --locked -p sakti-apply-patch -p sakti-hashline-edit -p sakti-host` passes all ported upstream tests + new Host confinement/approval tests.
- `nix develop .#cargo -c cargo-clippy clippy --locked --workspace --all-targets -- -D warnings` passes cleanly.

---

## Phase 3: Host `web_fetch` (Ported from `/tmp/oh-my-pi`)

### Scope & Decisions
1. **Port `/tmp/oh-my-pi/crates/web` (`d2bc257862`) as a sans-I/O workspace crate `crates/web-reader`:**
   - `omp-web` has **zero internal `omp-*` dependencies** (only `base64`, `encoding_rs`, `flate2`, `html5ever`, `jiff`, `memchr`, `quick-xml`, `regex`, `serde_json`, `smallvec`, `url`, `zstd` — several already in Sakti's lockfile).
   - Port its sans-I/O `Reader` state machine, HTML DOM selector (`select/*`), Markdown & plain-text renderers (`write/markdown.rs`, `write/text/*`), charset/compression decoding (`decode.rs`), content sniffing (`sniff.rs`), bot-wall detection (`wall.rs`), feed/alternate strategy (`feed.rs`, `strategy.rs`, `facts.rs`, `embedded.rs`), and read-only public site handlers (`sites/*` where no external credentials or remote scraping proxies are required).
   - Configure `Reader` with `browser: false` and `remote: vec![]` so execution is strictly direct HTTP(S) + local extraction with no headless browser, Firecrawl key, or third-party proxy.
2. **Build Sakti's SSRF-safe Rust HTTP transport (`apps/host/src/toolkits/workspace/web_fetch.rs`):**
   - Port transport behaviors from `/tmp/oh-my-pi/packages/coding-agent/src/web/{read.ts, http-session.ts}`:
     - Public `http://` and `https://` URLs only; reject embedded credentials (`user:pass@host`), non-HTTP(S) schemes (`file://`, `data://`, `ftp://`, `gopher://`), and invalid URLs.
     - Manual redirect handling (max 10 hops), stripping sensitive origin headers (`authorization`, `cookie`, `proxy-authorization`, `referer`) on cross-origin redirects, and bounded single-retry on `429` (`Retry-After` capped at 10s).
     - Strict **SSRF & DNS-rebinding defense** before every request and every redirect hop: resolve DNS explicitly via `tokio::net::lookup_host`, reject any host resolving to loopback (`127.0.0.0/8`, `::1`), RFC1918 private ranges (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`), link-local / cloud metadata (`169.254.0.0/16`, `fe80::/10`), CGNAT (`100.64.0.0/10`), IPv6 ULA (`fc00::/7`), unspecified (`0.0.0.0`, `::`), multicast, or IPv4-mapped IPv6 equivalents (`::ffff:127.0.0.1`, etc.); pin the `reqwest` connection to the validated `SocketAddr` via `ClientBuilder::resolve`.
     - Bounded response streaming: cap raw download bytes (e.g., 5 MiB), cap returned text page (e.g., 64 KiB with overflow artifact support via existing `save_overflow_artifact` if truncated), and clamp timeout (default 20s, max 60s, bounded by remaining Code Mode script budget and `stop` watch channel).
3. **Tool contract & separate permission policy:**
   - Expose bare `web_fetch({ url, format?, max_chars?, timeout_ms? })` where `format` defaults to `"markdown"` (`"markdown" | "text" | "raw"`).
   - Output: `{ url, final_url, status, content_type, title?, content, truncated, overflow_id? }` (and clear structured error for HTTP 4xx/5xx, blocked private address, binary/unsupported content-type, or wall).
   - Add an explicit `allow_web_fetch: bool` capability in `apps/host/src/toolkits/codemode/roles.rs`, **separate from `allow_read_tools`**:
     - Disabled (`false`) for `Verify`, `Assessment`, `SubagentGeneral`.
     - Enabled (`true`) for `Captain`, `ProjectOnboarding`, `LeaderSpecify`, `LeaderBuild`, `BuildWorker`, `SubagentExplore` (and confirm whether `web_fetch` requires approval in `AskForApproval` mode or is read-only external access — default proposal: read-only network fetch requires no workspace write lease, gated by `allow_web_fetch` and optionally approval-gated in `AskForApproval` if desired; see Open Decisions).
   - **Web search remains runtime-provided:** Keep Codex's existing native `web_search` admission; track Mistral Vibe's explicit native `web_search` exception as a separate provider-adapter follow-up (per [native-runtime-tool-filtering.md](../research/native-runtime-tool-filtering.md)).

### Test Suite to Port & Add
- Port the **453 Rust unit tests** from `/tmp/oh-my-pi/crates/web/src/**` into `crates/web-reader` (filtering only remote-proxy/headless-browser-specific tests).
- Port HTTP transport test scenarios from `/tmp/oh-my-pi/packages/coding-agent/test/tools/fetch-*.test.ts` (HTTP status handling, user-agent ladder retry, raw mode, redirects, markup token preservation, binary response handling, timeout/abort) using a local `axum` / `tokio::net::TcpListener` test harness (with a test-only loopback allow override so production SSRF checks stay fail-closed).
- Add dedicated SSRF regression tests: loopback IPv4/IPv6, RFC1918, `169.254.169.254`, IPv4-mapped IPv6, redirect from public-mock to loopback, URL credentials, non-HTTP schemes, oversize body truncation, and cancellation mid-stream.

### Verification & Exit Criteria
- `forge test --fast --locked -p sakti-web-reader -p sakti-host` passes all ported reader tests + transport/SSRF/role-gating tests.
- Verify `Verify`, `Assessment`, and `SubagentGeneral` neither discover nor can execute `web_fetch`.

---

## Phase 4: Sandboxed Bash Expansion, Private Read-Only Git View & Removal of `git.*`, `move`, and `rm`

This phase follows strict safety ordering: **prove every replacement first, then delete the old tools.**

### Step 4A: Private Read-Only Git View in Bubblewrap `bash`
- **Problem today:** `apps/host/src/toolkits/workspace/bash.rs:184-196` hides `/workspace/.git` with an empty read-only tmpfs (for directories) or `/dev/null` (for linked worktree `.git` files). As a result, `git status`, `git diff`, `git log`, and `git show` cannot run inside `bash`.
- **Implementation in `apps/host/src/toolkits/workspace/bash.rs`:**
  - Before launching `bwrap`, inspect `/workspace/.git` via the pinned root FD (`pin`):
    - **Linked worktree (`.git` is a regular file with `nlink == 1`):** Parse `gitdir: <admin_dir>` and `<admin_dir>/commondir` on the Host using the exact descriptor/stamp verification logic already established in `apps/host/src/workers/codemode.rs` (`Binding::line`) and `builds/git`. Verify both paths are canonical, owned by the Host/repo, and match the authorized checkout.
    - **Standard checkout (`.git` is a directory):** Pin the `.git` directory FD directly.
  - Synthesize a minimal, **strictly read-only** Git metadata mount inside the Bubblewrap namespace (e.g., `/run/sakti-git`):
    - Mount read-only (`--ro-bind` / `--ro-bind-fd`) ONLY the read-only pieces Git inspection needs:
      - Worktree admin metadata: `HEAD`, `index`, `commondir` (synthesized pointing to `/run/sakti-git/common`), and `packed-refs` if present.
      - Common object store & refs: `objects` (read-only), `packed-refs` (read-only), and the authorized `refs` view (read-only) — **excluding** `hooks`, `config` (replace with a minimal sanitized read-only `config` with `[core] repositoryformatversion = 0` and no `credential.helper`, `fsmonitor`, `core.sshCommand`, or `includeIf`), `worktrees/` (sibling worktrees hidden), and any mutable lockfiles.
    - Bind a synthesized read-only `/workspace/.git` file containing `gitdir: /run/sakti-git/worktree` (`--ro-bind-data`).
    - Set `--setenv GIT_CONFIG_NOSYSTEM 1` and `--setenv GIT_CONFIG_GLOBAL /dev/null` inside `bwrap` so host/global Git configs and hooks never leak.
  - **Fail-closed invariants:**
    - `git status`, `git diff`, `git log`, `git show`, `git rev-parse`, `git branch --show-current` succeed against the authorized worktree.
    - Any Git write (`git add`, `git commit`, `git checkout`, `git reset`, `git tag`, `git branch -D`, `git config`, `git gc`) fails immediately with read-only filesystem / permission error, leaving the Host repository, index, refs, and sibling worktrees untouched.
    - Host-owned Git mutations (e.g., Worker slice completion commits or Onboarding dirty commits) remain outside `bash` or go through explicit Host operations. *(Note: double-check Worker commit workflow — if Workers currently commit via Host or via `bash`, confirm whether Worker `bash` keeps RO Git view while `worker.complete` handles staging/commit or whether Workers need writable worktree index/HEAD on their assigned branch only; see Open Decisions.)*

### Step 4B: Enable Sandboxed Bash for `LeaderSpecify` & `ProjectOnboarding`, and Close Verify/Captain Git Consumers
1. **Enable `bash` for `LeaderSpecify` and `ProjectOnboarding`:**
   - Update `apps/host/src/toolkits/codemode/roles.rs`: `allow_bash = matches!(role, ProjectOnboarding | LeaderSpecify | LeaderBuild | BuildWorker)` (default timeout 120s, max 600s).
   - Wire `ApprovalContext` (tied to the Mission's / Onboarding's permission mode via `ApprovalBroker`) and `command_guard` into:
     - `apps/host/src/missions/specify/bindings.rs` (`LeaderSpecify` runs in the Mission worktree).
     - `apps/host/src/projects/onboarding/codemode.rs` (`ProjectOnboarding` runs in the isolated Onboarding worktree).
   - Update `OnboardingDispatcher::inspected()` and `prior_inspection()` (`apps/host/src/projects/onboarding/codemode.rs:66-98`) so repository inspection evidence no longer relies on `git_*` tool names (accepts `read`/`ls`/`find`/`grep`/`codedb.*` and read-only repo checks, while preserving compatibility for historical `git_*` rows in SQLite).
2. **Verify pinned diff & commit evidence (`apps/host/src/missions/verify/`):**
   - Verify has no `bash` (commit-pinned read-only). Today it calls `git_show` (commit message only; diff stripped at `verify/codemode.rs:134-136`) and `git_log` (pinned commit header) and checks `Evidence::on_tool_finished` for `git_show`/`git_log`.
   - Give Verify explicit Host-provided pinned evidence directly:
     - Include the pinned commit summary, changed file list (already filtered by `snapshot_read::allowed`), and bounded safe diff directly in the Verify turn context or via a small pinned read-only `verify.diff` / `verify.commit` binding in `VerifyDispatcher` that enforces `snapshot_read::allowed`, `review::evidence_safe`, and `snapshot_read::TOTAL` evidence budget.
     - Update `Evidence::on_tool_finished` to recognize `read`, `ls`, `grep`, `find`, `codedb.*`, and the pinned Verify evidence binding.
3. **Captain base-branch metadata (`apps/host/src/plan/codemode.rs`):**
   - `projects_in()` already resolves `default_branch`; extend `project.list` and `project.open` responses to also return validated local `branches` (`refs/heads/...` names, bounded) so Captain can validate any user-requested base branch for `mission.propose` without calling `git_branches`.

### Step 4C: Remove All 5 Dedicated Git Tools + `move` and `rm`
- **Only after Steps 4A and 4B pass all cross-role tests:**
  1. Remove `git_status`, `git_diff`, `git_log`, `git_show`, and `git_branches` from:
     - `apps/host/src/toolkits/codemode/catalog.rs`
     - `apps/host/src/toolkits/codemode/mod.rs` (remove `"git"` namespace and `git_tools::execute` dispatch)
     - `apps/host/src/toolkits/codemode/roles.rs` (remove `"git"` from `deferred_namespaces`)
     - `apps/host/src/toolkits/codemode/declarations.rs` (replace `api('git')` prompt example)
     - `apps/host/src/toolkits/workspace/git.rs` (delete `execute()` tool entry point while keeping internal `blob`, `tree`, `is_file`, `MAX_BLOB` helpers used by Verify's pinned `scan::execute`).
  2. Remove `move` and `rm` from:
     - `apps/host/src/toolkits/codemode/{catalog.rs, mod.rs, roles.rs, approvals.rs}`
     - `apps/host/src/toolkits/workspace/fs.rs` (delete `move`/`rm` arms and unused `rename`/`visit` helpers if no longer called — verify `apply_patch` handles file moves/deletes through its own locked `PathPolicy` operations, and shell `mv`/`rm` work inside sandboxed `bash`).
  3. Keep Client icon/label compatibility for historical `git_*`, `move`, and `rm` receipts in `apps/client/src/domains/chat/parts/activity-icons.ts`.

### Verification & Exit Criteria
- Dedicated Bubblewrap integration tests in `apps/host/tests/codemode_bash_and_approvals.rs` prove:
  - Linked worktree and standard checkout both run `git status`, `git diff`, `git log -n 5`, `git show HEAD --stat` inside `bash`.
  - `git commit`, `git add`, `git checkout`, `git config` fail closed inside `bash`; sibling worktree files/refs and host `~/.gitconfig` are invisible.
  - `LeaderSpecify` and `ProjectOnboarding` can execute approved `bash` commands inside their isolated worktrees and are gated by `PermissionMode`.
- Verify tests confirm Verify inspects pinned diff/commit evidence without any `git_*` tool, cannot access live `HEAD` or denied paths, and still satisfies the verdict evidence gate.
- Captain tests confirm `project.list`/`project.open` expose valid local base branches for `mission.propose`.
- Catalog/dispatch tests across all 10 `CodemodeRole` variants confirm `git_*`, `move`, and `rm` are completely absent and rejected if called.

---

## Phase 5: Build Leader Worker-Takeover Operation & Prompt Alignment

### Step 5A: Explicit Build Leader Slice-Takeover Operation
- **Policy:** During Build, the Leader delegates slices to Workers first. When a Worker stops (error, credit exhaustion, timeout, stuck attempt) and the remaining work on that slice is small, the Leader may explicitly take over the slice rather than spawning another Worker.
- **Durable state & Host wiring (`apps/host/src/missions/work_slices/{store.rs, toolkit.rs, claims.rs, trees.rs}` & `apps/host/src/missions/specify/bindings.rs`):**
  1. Add a takeover action to `work_slice.manage` (e.g., `action: "take_over"`, `slice_id`, `reason`) — or dedicated `work_slice.take_over({ slice_id, reason })` — granted only to `LeaderBuild` when `stamp.active` and not `merge_fenced`.
  2. Inside the `IMMEDIATE` SQLite transaction:
     - Verify the target slice is in a terminal stopped/failed/interrupted state (never steal an active running Worker without first cancelling/fencing it).
     - Fence the prior Worker attempt version so no late Worker receipt, commit, or retry can advance the slice.
     - Record an explicit ownership transition (`owner_kind = 'leader'`, preserving the prior Worker attempt ID and checkpoint commit/tree reference for auditability).
     - Expose the slice's worktree/branch (preserving any usable Worker commits and uncommitted checkpointed changes) to the Leader's turn grant, and trigger CodeDB readiness/invalidation on that checkout.
  3. Add a completion path (e.g., `work_slice.complete_takeover` or reusing `work_slice.manage({ action: "complete_takeover", slice_id, summary, checks })`) that validates the Leader's clean commit on the slice branch, integrates it through the **same** integration pipeline, and routes the combined Mission candidate through **fresh Verify** (never bypassing Verify or human merge approval).
  4. Persist schema migration cleanly in `apps/host/src/db/` and add upgrade coverage in `apps/host/tests/host_db_migrations.rs`.

### Step 5B: Prompt & Documentation Alignment
- Update every role prompt in `crates/runtime-contract/src/prompts.rs` (`COMMON`, `CAPTAIN`, `ONBOARDING`, `SPECIFY`, `BUILD_GRAPH`, `BUILD_LEADER`, `WORKER`, `VERIFY`, `REWORK`, `DELIVERY`, `MERGE_ASSESSMENT`, `EXPLORE_SUBAGENT`) so:
  - Every referenced tool name matches the final canonical catalog (`skill.read`, `subagent.run`, `project.*`, `mission.*`, `onboarding.*`, `specify.*`, `build.*`, `orchestration.*`, `worker.*`, `work_slice.*`, `script.manage`, `verify.*`, `assessment.*`, bare `read`/`hashline_edit`/`apply_patch`/`edit`/`write`/`ls`/`find`/`grep`/`bash`/`web_fetch`).
  - Stale pre-Code-Mode tool names (`inspect_project`, `propose_onboarding_setup`, `read_review_file`, `find_explore_files`, `read_explore_file`, `submit_work_slice_graph`, `propose_repair_slices`, `get_verify_findings`, `create_mission`) are removed.
  - `ONBOARDING` and `SPECIFY` reflect their editing + sandboxed Bash authority in their isolated worktrees (while still requiring human approval for phase transitions / commits / merges).
  - `BUILD_LEADER` states the delegation-first policy and the explicit takeover rule for small remaining work after a Worker stops.
- Update [docs/architecture/protocol.md](../architecture/protocol.md) and [docs/development.md](../development.md) if any wire event or tool-activity naming changed.

### Verification & Exit Criteria
- End-to-end Host test in `apps/host/tests/work_slice_host_e2e.rs` proves:
  1. Leader launches a Worker on slice S; Worker makes partial progress and stops with an error.
  2. Leader calls `work_slice.manage({ action: "take_over", slice_id: "S", ... })`; stale Worker attempt is fenced (late receipt rejected); Leader sees preserved Worker changes, finishes the slice, and completes takeover.
  3. Host integrates the Leader-finished slice and runs fresh Verify before allowing merge.
- Full workspace verification gate:
  ```sh
  nix develop -c forge fmt --all -- --check
  nix develop -c forge test --fast --locked --workspace
  nix develop .#cargo -c cargo-clippy clippy --locked --workspace --all-targets -- -D warnings
  nix develop -c forge build --locked -p sakti-host
  SAKTI_SMOKE_HOST_BIN="$PWD/target/debug/sakti-host" scripts/smoke-host.sh
  nix develop -c nsh check apps/client
  nix develop -c nsh test apps/client
  ```
- Live multi-provider qualification check on Pi, Codex, and Mistral Vibe with a disposable Project verifying outer `sakti_codemode` catalog discovery, anchored `read` + `hashline_edit`, `apply_patch`, `web_fetch`, and read-only Git inside `bash`.

---

## Locked-In Decisions

1. **Worker commits under Phase 4A (Private Read-Only Git View):** Keep `bash`'s Git view strictly read-only everywhere; Host-owned `worker.complete` (and Leader takeover completion) creates the validated slice commit.
2. **`web_fetch` approval behavior in `AskForApproval` mode (Phase 3):** Auto-allow on roles with `allow_web_fetch: true` (matching `read` and Codex `webSearch`), while keeping SSRF/private-network blocking and `Verify`/`Assessment`/`SubagentGeneral` denial unconditional.
3. **Crate layout (Phases 2–3):** Keep Host-wired toolkits in `apps/host/src/toolkits/`, and put the three pure, Host-agnostic ported engines in standalone workspace crates: `crates/apply-patch`, `crates/hashline-edit`, and `crates/web-reader` (mirroring `crates/scheduler` and `crates/mission-diff`).

## Phase Progress Checklist

- [x] **Phase 1:** Code Mode API Surface, Dotted Groups, Compact Outer Catalog & CodeDB Collision Removal *(verified: 1971 workspace tests + clippy + oxlint pass)*
- [x] **Phase 2:** Editing Stack (`crates/apply-patch`, `crates/hashline-edit`, anchored `read`, tiered edit guidance) *(verified: 135 crate tests + 236 Host codemode/approval tests + clippy pass)*
- [x] **Phase 3:** Host `web_fetch` (`crates/web-reader` + SSRF-safe transport + `allow_web_fetch` role policy) *(verified: 453 web-reader tests + SSRF/transport/role-gating tests + clippy pass)*
- [x] **Phase 4:** Private RO Git View in Bubblewrap `bash`, Bash for Specify & Onboarding, Verify/Captain Git evidence, remove `git.*` + `move` + `rm` *(verified: 23 unit + bwrap RO Git view + 626 integration tests + clippy pass)*
- [x] **Phase 5:** Build Leader Worker-Takeover Operation, Prompt Alignment & Full Verification *(verified: 2681/2681 workspace tests + smoke-host + workspace clippy -D warnings + oxlint pass)*

## UI readiness follow-up

- Keep required Project workflow skills in the turn instructions. Empty workflow selections remain valid. For turns granted `skill.read`, include a bounded catalog of enabled skill names and descriptions. Use `skill.list({offset})` to continue browsing and `skill.read({name,path})` for an enabled skill’s relative supporting files. Omitting `path` reads `SKILL.md`.
- Show file targets and the submitted edit preview in permission cards. Show patch targets and fetched URLs in the activity timeline, and use Git activity icons for pinned Verify evidence.
- Show “Leader took over” in Orchestration when the Host reports the old Worker attempt was fenced for takeover.
