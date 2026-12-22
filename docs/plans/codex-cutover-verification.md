# Codex cutover verification

**Status. First returned patch pair did not meet cutover acceptance.** See [first verification pass](#first-verification-pass) for what passed and what still needs work. Keep this file outside the handoff directory so it remains easy to find after the artifacts are archived.

## Starting point and reproduced failures

- Apply `1797298880-codex-worker-scopes` first and `1797298880-codex-app-server-client` second. They share the frozen `Tree::required_worker_scope` / `verify` / `reap` contract and together enable the production Codex Worker route. The [batch directory](../../.dot/1797298880-batch-codex-cutover) contains both prompts and the source ZIP. Look for the same directory under `.dot/archive/` after integration.
- Shared snapshot starts at commit `16a9e50d266769508a2c235e9fccf108331a7b78` with the intentional local parser experiment present. Its `apps/host/src/worker_execution/codex/mod.rs` preimage is Git blob `b73547bf4980373f93ca8ac89cb6ee558a304df8`. The snapshot ZIP SHA-256 is `e031e6ffdc79ecd4e30c9fb2475c6cddfcc41ff567f3784c49909b5e09280182`. The new shared client supersedes the local parser experiment. Preserve unrelated work and reconcile drift explicitly.
- The live baseline used installed Codex 0.174.0 and `gpt-6-luna` in a disposable single-Project Mission. The current process filter separately prevented the Code Mode helper from establishing job control. Its exec returned `EPERM`. A separate direct-shell probe also failed under the same restrictions. The native helper failure and the protocol failure require independent verification. [Process ownership research](../research/codex-worker-process-ownership.md)
- The post-tool protocol failure was confirmed on the live Worker. The app-server sent a valid timestamped rate-limit notification with no thread ID. Sakti rejected the extra envelope field, misclassified the account notification as an invalid turn event and sent `turn/interrupt` immediately. A replay using the old predicate rejected that shape and accepted it with only the timestamp removed. Routing discovery before dispatch also carried the timestamp. These minimized frames preserve the wire shape without depending on a temporary trace.

```ndjson
{"method":"account/updated","params":{"authMode":"chatgpt","planType":"plus","reason":"workspaceRoutingReady"},"emittedAtMs":123}
{"method":"account/rateLimits/updated","params":{"rateLimits":{}},"emittedAtMs":456}
```

## Gate 1 — Assemble and inspect

1. Locate each result ZIP using the Dot handoff workflow. Inspect the ZIP entries before extracting. Read both `HANDOFF.md` files, list their patch paths, and compare the implementation and claimed tests against the original prompts. Verify that the two patches have disjoint file ownership and agree on the frozen launcher contract. Check that the exact preimage for the existing parser change matches or reconcile it in an isolated checkout before touching that local work.
2. Preview both patches with `git apply --stat` and preflight `git apply --check` in order. Apply the scope patch and verify its standalone process tests. Apply the app-server patch second. Follow the Dot workflow for application and conflict handling. Capture the exact resulting commit or diff, shell/toolchain, and installed and managed binary versions. Repeat tests on the assembled tree before publishing either patch as accepted.
3. Read the production call paths. Probe, Plan, Independent Verify and both Codex Worker launch sources must use the shared client. Installed lookup wins over managed fallback. The Worker paths require verified scope admission and acknowledge durable dispatch before writing `turn/start`. Plan and Verify retain pre-execution restrictions. Confirm the verification and publication gates still own the final decision. Check other provider paths for accidental behavior changes.
4. Follow [COMMITS.md](../../.agents/references/COMMITS.md) for scoped commits and [the Dot handoff workflow](../../.agents/skills/dot-handoff/SKILL.md) for archival after successful verification. Keep the runbook and any pending or failed artifacts available. If both patches are needed for a check, record that result against the assembled tree.

## Gate 2 — Offline regression and integrated checks

Use the new test names and commands returned by Dot in addition to these existing entry points. Verify the fixtures exercise the actual shared client and scope interface. A helper-only test cannot establish a production call-path fix.

```sh
git diff --check
git diff --cached --check
nix develop .#cargo -c cargo-fmt fmt --all -- --check
nix develop .#cargo -c cargo-clippy clippy --locked --workspace --all-targets -- -D warnings
nix develop .#cargo -c cargo test --locked -p sakti-host --test acp_process_scopes --test codex_worker_adapter --test harnesses_service
nix develop .#cargo -c cargo test --locked -p sakti-host --test native_resume_conformance --test worker_native_resume --test single_project_mission_lifecycle
nix develop .#cargo -c cargo test --locked --workspace
nix develop .#cargo -c scripts/smoke-host.sh
```

| Area | Required evidence |
| --- | --- |
| Wire replay | The reproduced rate-limit and routing notifications survive before and after the start reply. Unknown and additive informational frames leave a valid turn progressing. Failed and interrupted turns produce distinct outcomes. Correlation rejects foreign thread/turn completion, malformed or ambiguous frames, and stale replies. Unauthorized known and unknown server requests get an explicit refusal and cannot execute. |
| Authority and selection | Probe and role launch resolve the correct binary, verified account, model and effort. Pagination works. Wrong identity, unavailable restrictions, unauthorized refresh, and integrity failure on managed install produce typed errors. No silent fallback to another account, model or execution mode. |
| Plan and Verify | Confirm that the stock runtime enforces its read-only sandbox before dispatch. A real Plan turn must stage a proposal via the Host-bound MCP server and resume the same native thread after restart. Verify must read candidate evidence through its pinned grant. Exercise ungranted and revoked calls at the Host boundary. Native inspection tools can remain available. |
| Resume | Resume opens the exact original native thread on an established boundary. Archive, closing, active writer, and missing history get distinct treatment. Mismatched account, thread or checkout binding blocks. An ambiguous write or dispatch is retained and never automatically replayed. New rollout metadata has no authority to advance a Worker. |
| Scope | No manager, failed binding or wrong invocation cannot launch a required-scope Worker. Empty proof follows exact membership and receipt verification. A failure for Worker A leaves its receipt held while B can finish. Root-integrity faults fail closed. Cancellation, Drop and detached descendants are covered, including a legacy launch in the same Host and proof that it cannot steal a Tokio child’s exit status or leave adopted zombies. |
| Publication | Valid turn completion still requires scoped cleanup and the existing Git/commit checks. An uncertain reap, missing completion acknowledgement or dirty/unverified result cannot publish. A harmless post-completion stdout delay alone cannot mislabel a proven successful run as a protocol failure. |

## Gate 3 — Real Linux ownership and provider checks

Use a delegated user-systemd cgroup v2 login, disposable repositories, fresh isolated Host roots and authorized test credentials. Record installed executable identity and version outside the registry's managed version, then tell the fixtures which source to exercise. Follow the local opt-in and credential handling instructions for each case. Keep output limited to sanitized state and protocol metadata. [Native restart and role fixture instructions](../../apps/host/tests/native_resume_conformance_fixtures/README.md)

1. Run the existing ignored crash test and all new real scope tests from the Worker scopes handoff. Exercise normal job control, mixed legacy and scoped launches, cancellation during a command, cleanup with a separate process group/session, and abrupt Host loss. After restart, verify the exact scope receipt and empty proof or an explicit unresolved hold. Run a concurrent Worker and confirm its result survives cancellation of its sibling.

   ```sh
   nix develop .#cargo -c cargo test --locked -p sakti-host --test acp_process_scopes real_user_manager_crash -- --ignored --exact --nocapture
   ```

2. Run production **installed** Codex Plan, Independent Verify and Worker. Plan stages a proposal and follows up across Host restart on the same saved thread. Verify exercises the real queue with pinned evidence and a checkable verdict. Check the read-only sandbox and enforce each Sakti grant at the Host boundary. Worker sends a real tool-using turn in its disposable worktree and records a verified commit, the exact source and resolved selection, and positive scope proof.
3. Run the **managed** Codex fallback on a separate fixture that removes installed Codex from the trusted PATH while retaining required toolchain binaries. Verify official artifact identity and integrity, then exercise the same client and installed-versus-managed source assertion on the normal Host. Check that managed live fixtures identify the native release. The old Independent Verify fixture pins the ACP package version, so a fixture blocked on that version needs a reviewed Codex-only update before this check counts. Test the configured login/model contract for both routes. Check the owner binding and behavior on expiry without refreshing or consuming a user-owned token from a disposable copy.
4. Run the configured Codex native restart matrix for clean continuation, interruption cuts, changed owner, and replaced worktree. Record whether a result uses a shipping Host or a crash-cut test Host. Treat them as different claims. A fixture configured to fail closed proves rejection and does not count as a successful provider turn.
5. Run the real single-Project Mission acceptance check delivered with the second patch. Confirm both Code Mode and direct shell/PTY execution in separate scoped Worker turns using the intended runtime configuration. Require positive cleanup, expected commit, Independent Verify, approved Merge, final `Done`, and the same merged commit and status after restarting the Host. In a separate interrupted attempt confirm ambiguous dispatch is held through restart and never published or replayed. If the current environment cannot exercise a requested mode, leave that row blocked with the precise reason.

## Evidence and handback

Record each gate as **pass**, **fail** or **blocked**. For each row capture the exact command, exit code, covered behavior, and a sanitized evidence path. A command skipped or a test ignored by default is pending until run explicitly. Report the assembled commit, actual executable sources and versions, model/effort, dispatch and reaped status, and whether the provider run used the shipping Host. Keep credentials, raw frames, prompts, transcripts and account details out of result notes.

Call the cutover verified only when offline checks, real scope/restart checks, installed and managed provider checks, and the shipping-Host Mission all have affirmative evidence. If a gate fails, record the first violated invariant, isolate the failing replay or fixture, and repair or return a Dot FIX handoff. Preserve the durable receipt for any unresolved operation and let the owning Host reconcile it.

## First verification pass

The original result ZIPs passed integrity checks and both patches applied in order to the recorded preimage in a detached verification worktree. The patches were not applied to the shared checkout, committed or archived.

- **Pass.** The scope suite passed 48 offline checks and all three opt-in real user-systemd checks, including mixed scoped and legacy jobs, abrupt Host loss, and detached descendant recovery. The Codex Worker suite passed 38 checks, including timestamp replay. The basic Host smoke test passed.
- **Pass.** Installed Codex 0.174.0 and the managed native fallback both completed the shipping Host Worker entry check with durable native boundaries and positive reap evidence. For the managed check, the installed executable was absent from the test PATH. A separate disposable Mission reached Build with installed Codex. Its Worker used the Code Mode `exec` tool, passed the fixture check, and committed the expected edit. The Worker record showed successful dispatch and reap. This proves the installed Code Mode case through the Worker commit only.
- **Pass.** The real configured Codex native restart matrix passed on the crash-cut test Host. It covered same-session continuation, scope cleanup and no replay at both interruption cuts, plus rejection when the credential, worktree, principal or runtime binding changed.
- **Fail.** The installed Plan entry fixture failed its initial turn (`harness_failed`). The real Independent Verify fixture reported `policy_unsupported`, `not_dispatched` and zero reply bytes. An isolated stock app-server probe sent the returned adapter's restricted settings and read back effective config. Codex 0.174.0 omitted `tools.update_plan.enabled` and `tools.experimental_request_user_input.enabled`. The shared exact-subset audit requires both before dispatch. Verify safe enforcement through a supported config surface. Do not simply accept unverifiable tool settings.
- **Fail.** A normal provider `turn/completed` status of `failed` still maps to `protocol_error` for ordinary errors. The new replay test explicitly asserts that mapping. The handoff requires a provider failure outcome distinct from a malformed frame.
- **Fail.** Rustfmt reported differences. Strict Clippy failed on the unused `Rpc::is_native` method. The combined targeted test invocation reported three failures in `harnesses_service`; all three passed when rerun serially. The workspace run completed with exit 101 and seven failed test targets, including startup errors and timeouts. Two sampled Agent Toolkits failures passed on a serial rerun. The reason for the failures under parallel execution remains unconfirmed. The local workspace log is `/tmp/sakti-codex-cutover-verify.8KodQJwv/workspace-tests.log`.
- **Pending.** The approved Merge and restart check needs a working Independent Verify role. The returned Mission script checks existing final state. It does not drive a Mission, inspect the tool mode or restart the Host. The direct-tool attempt selected `gpt-5.5` and received `unsupported_configuration` before dispatch. It leaves live direct shell/PTY execution unverified.

## Shared-adapter verification

- The installed Codex 0.174.0 Mission driver passed with `gpt-6-luna` at low effort. Plan staged the exact proposal via MCP. The Worker used Code Mode, committed the expected edit, and recorded scope cleanup. Independent Verify passed, Merge reached Done, and the read-only checker passed before and after Host restart. The follow-up recalled the original marker and saved the same native thread ID.
- The separate installed direct-shell probe passed with the same model. It ran one `exec_command` with a PTY and confirmed the committed edit and empty scope.
- The Worker suite covers absolute worktree links in the assistant's reply. Those links become relative before publication. The existing guard still checks other Host-private paths and credentials.
- Pi with `kei/muse-ember` staged a Mission through MCP, resumed Plan after restarting the Host, and proposed pinned references in Specify. The focused Independent Verify test read a marker from the pinned candidate and passed. The selected Pi version was 0.99.0 with pi-acp 0.0.36.
- The two-Project Pi fixture progressed through Specify and both controlled Workers. Its live Verify turn did not finish within the 180-second exchange deadline, and the Host persisted `harness_timeout` without a verdict. The focused Verify pass and the full fixture timeout are separate results.
- The two-Project Pi fixture passed in 185.61 seconds with `kei/gpt-6-luna` for both Specify and Verify. Verify returned the marker from the exact reviewed commit.
- The managed Codex Worker check passed with `gpt-6-luna` at low effort and no installed Codex on the fixture's PATH. Host installed its pinned runtime, dispatched the Worker, recorded a native boundary, and reaped the process scope.
- The scope, Worker, harness and toolkit suites, live user-systemd scope tests, strict workspace Clippy, formatting check, and Host smoke passed.

Reproduce the disposable installed run using the [live Mission driver instructions](../../apps/host/tests/native_resume_conformance_fixtures/README.md#codex-cutover-live-single-project-acceptance).
