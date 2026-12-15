# Worker native restart conformance

Local Linux acceptance only. This run downloads the managed adapters, performs
real authentication checks, and may incur provider charges. Use a dedicated
test user, disposable provider credentials, a trusted toolchain and network,
and an isolated machine with no other sensitive work. Full Access is real.
Do not run this on ordinary CI. Normal tests check the six pins and offline preflight labels.

## Run from the repository root

1. Use a Linux login session with a functioning user systemd manager and cgroup
   v2, Git, Python 3.10+ with sqlite3, Node/npm, uv, Python 3.12 for Vibe and the pinned native Pi
   0.99.0 installation discoverable on trusted PATH. The Host checks the real
   managed payloads and versions, not a global agent executable or mock peer.
2. In **Worker Settings** of a dedicated test Host, configure the Codex/OpenAI,
   Antigravity/Google and chosen Pi provider slots. Stop that Host. Set
   `SETTINGS` to its absolute, canonical data directory. This is **not** the
   running root. Only the corresponding owner-private managed slot is copied,
   into a fresh private slot, after installation. The source stays untouched.
   No CLI login, ambient API key, Plan profile, or manually fabricated Vibe
   slot is accepted. Never put keys in the commands or a result.
3. Set `CODEX_MODEL`, `ANTIGRAVITY_MODEL` and `PI_MODEL` to explicit catalog IDs
   available to those accounts (Pi: `provider/model`). Optional nonsecret
   `SAKTI_NATIVE_{CODEX,ANTIGRAVITY,PI}_LEVEL` values default to `high`; use the
   exact supported reasoning_effort (Codex) or thought_level (others).
   If a managed Vibe slot is introduced, set `SAKTI_NATIVE_VIBE_MODEL` and
   `SAKTI_NATIVE_VIBE_LEVEL` (thinking) and review the credential join first.

```bash
nix develop .#cargo -c env -u CARGO cargo test --locked -p sakti-host --test native_resume_conformance
nix develop .#cargo -c env -u CARGO SAKTI_NATIVE_LIVE=1 \
  SAKTI_NATIVE_SETTINGS_ROOT="${SETTINGS:?}" SAKTI_NATIVE_CODEX_MODEL="${CODEX_MODEL:?}" \
  SAKTI_NATIVE_ANTIGRAVITY_MODEL="${ANTIGRAVITY_MODEL:?}" SAKTI_NATIVE_PI_MODEL="${PI_MODEL:?}" \
  bash apps/host/tests/native_resume_conformance_fixtures/live.sh
```

For Vibe, select a profile with an active OS keyring login and a model and
thinking level advertised by the pinned ACP runtime. Run under the same
desktop login so the fixture can reach the keyring. Keep uv and Python 3.12 on
PATH in the Cargo shell.

```bash
nix develop .#cargo -c env SAKTI_NATIVE_LIVE=1 \
  SAKTI_NATIVE_CONFIGURED_VIBE_DIR="${VIBE_HOME:-$HOME/.vibe}" \
  SAKTI_NATIVE_VIBE_MODEL="${VIBE_MODEL:?}" SAKTI_NATIVE_VIBE_LEVEL="${VIBE_LEVEL:?}" \
  bash apps/host/tests/native_resume_conformance_fixtures/live.sh
```

The Vibe profile case checks both interruption cuts and rejects an
incompatible login configuration, a simulated different saved account binding,
and a replaced worktree. The test leaves the real keyring login in place.

For Codex, a file-backed ChatGPT login can be used in the Full Access case.
Pass the Codex home that contains the existing `auth.json` and choose a model
and reasoning level offered to that account. The fixture checks both
interruption cuts, a missing login, a simulated changed account binding, and
a replaced worktree.

```bash
nix develop .#cargo -c env SAKTI_NATIVE_LIVE=1 \
  SAKTI_NATIVE_CONFIGURED_CODEX_DIR="${CODEX_HOME:-$HOME/.codex}" \
  SAKTI_NATIVE_CODEX_MODEL="${CODEX_MODEL:?}" SAKTI_NATIVE_CODEX_LEVEL=low \
  bash apps/host/tests/native_resume_conformance_fixtures/live.sh
```

For a configured Pi model, run the Full Access case against a dedicated Pi
profile with a declarative model and its credential available to Host. The
fixture reads that profile in place and checks credential and worktree
mismatches as well as both interruption cuts. Specify the exact model and
thinking level supported by the profile.

```bash
nix develop .#cargo -c env SAKTI_NATIVE_LIVE=1 \
  SAKTI_NATIVE_CONFIGURED_PI_DIR="${PI_CODING_AGENT_DIR:?}" \
  SAKTI_NATIVE_PI_MODEL="${PI_MODEL:?}" SAKTI_NATIVE_PI_LEVEL=off \
  bash apps/host/tests/native_resume_conformance_fixtures/live.sh
```

The launcher resolves Cargo's fresh **unit-test** executable. Its ignored child
runs unchanged `crate::run()` with the normal migrations, exclusive data lock,
startup audit, scoped process owner, HTTP routes and dispatcher. An exact
owner-only fixture sentinel, inode, single local repository/attempt and
private child input guard the test-only join. The production Host independently
enrolls configured Pi models in Full Access. Use the unit-test binary for the
controlled crash cuts.
Only setup seeds SQLite (one approved local Build and open prepared chat);
no dispatch, permission, receipt, resume, or boundary is synthesized.

## Reading the single JSON result

Each adapter/mode has independent fresh roots for both crash cuts. The second
cut is skipped if prerequisites failed before the first cut. A blocked or
incomplete row makes the live target nonzero; inspect its phase and blocker.

| Agent | Mode | Managed ACP | Native | Expected path |
|---|---|---|---|---|
| Codex | Full Access | 2.14.0 | app-server 0.176.0 | thread/resume |
| Antigravity | Full Access | 1.5.29 | 1.5.29 | session/resume |
| Vibe | Full Access | 3.2.1 | 3.2.1 | session/load; currently blocked by external-only Worker slot |
| Pi | Full Access | 0.0.36 | 0.99.0 | switch_session |
| Pi | Ask for approval | 0.0.36 | 0.99.0 | fresh bridge + bounded read receipt |
| Pi | Accept edits | 0.0.36 | 0.99.0 | fresh bridge + bounded read receipt |

A fresh random non-secret marker enters only the initial granted prompt, not
the spec, worktree, reply (ACK), or new Host input. A first-Host-only claim
hold permits a real HTTP enqueue without dispatch. After SIGKILL, the next
Host must preserve that queue until HTTP Resume All. Check exact marker recall,
one successful prompt write, the native ID and previous operation chain, public
native provenance, unchanged effective fingerprint, Git identity and clean tip.
No legacy or missing-session rebuild is accepted.

The third turn is interrupted (a) before the dispatch transaction/ack, with an
owned process and durable unknown row, or (b) after the acknowledged write,
before reading a response, with a dispatched row but no new clean boundary.
The latter proves a local write, not remote processing. After reopening, issue
fresh and idempotent Resume All requests, observe real pump polls, and require
reaping, no resend, no previous-boundary reuse, and unchanged grants/receipts.
Restricted Pi must reject a stale decision against the earlier exact read.
This is not blanket proof of every provider action or permission behavior.

The credential checks bind a local slot generation or a configured Pi profile.
They provide local continuity evidence for the same selection across restarts.
Vibe Settings advertises external storage; joining that candidate needs a
reviewed managed Mistral Worker slot and check, not an ambient credential.

Report only the sanitized matrix. Never share raw roots, logs or transcripts.
Normal cleanup removes the temporary credential and root. If owned cleanup
cannot be confirmed, the result flags a retained private `/tmp/snr-*` fixture.
Reconcile that root through the Host's owned-scope recovery before removing it;
never kill a guessed process group or discard unresolved receipts.

## Production agent-role checks

To verify the Codex read-only role runner and admission gates offline:

```bash
nix develop .#cargo -c env -u CARGO cargo test --locked -p sakti-host --test harnesses_service \
  codex_role_runner_enforces_stripped_catalog_and_rpc_guards
```

See the [4 × 3 route and blocker matrix](../../../../docs/development.md#agent-role-matrix).
Run only individual approved rows locally, with dedicated accounts. Paid calls,
managed installation downloads, and Full Access are real. Use a clean Linux
x86_64/aarch64 login as above, no unrelated API keys or ACP executable
overrides, and no project customization in the fixture's ancestors. Use one
non-production profile with owner-private files (0600), trusted absolute paths
and the exact advertised model/option IDs. Set shell variables locally; do not
put credential values on the command line. The Pi role fixture uses an isolated
environment: choose a declarative profile that can authenticate without
inheriting extra environment variables, hooks or shell commands.

From the repository root in Bash, define these two launchers. Each invocation
creates a fresh root. The entry probe runs **the normal Host binary**, not the
native matrix's test registration. It calls the preferences endpoint with a
saved profile, sends two zero-Project Plan turns across restart and checks the
bound session, or seeds a prepared linked Work Slice after Host migrations,
uses HTTP Resume All, checks one dispatch, ACK, clean Git pin, effective
selection, native boundary where enrolled and a positively empty owned scope.
The independent Verify command runs the actual queue, Git pin inspection,
review adapter and verdict validation in a disposable test fixture. It does
not substitute a test model port. Never infer production enrollment from the
separate crash-cut candidate matrix.

```bash
role() {
  local role_name=$1 agent=$2
  shift 2
  nix develop .#cargo -c env -u CARGO SAKTI_ROLE_LIVE=1 SAKTI_ROLE="$role_name" \
    SAKTI_ROLE_AGENT="$agent" "$@" cargo test --locked -p sakti-host \
    --test native_resume_conformance real_host_agent_role -- --ignored --exact --nocapture
}
review() {
  nix develop .#cargo -c env -u CARGO -u SAKTI_VIBE_ACP_BIN -u SAKTI_PI_ACP_BIN \
    SAKTI_LIVE_VERIFY_AGENT="$1" SAKTI_LIVE_VERIFY_MODEL="$2" \
    SAKTI_LIVE_VERIFY_INSTALL="${INSTALL_ROOT:?}/harnesses/$1" \
    cargo test --locked -p sakti-host --bin sakti-host \
    missions::verify::tests::live_independent_verify -- --ignored --exact --nocapture
}
```

Use INSTALL_ROOT for the stopped test Host with pinned managed adapters,
PI_CODING_AGENT_DIR for the authorized Pi profile and VIBE_HOME for the Vibe
keyring profile. Export PI_CODING_AGENT_DIR before invoking review. Use
the desktop login that owns the Vibe keyring. An optional SAKTI_ROLE_OPTION
uses the exact ACP key=value pair (not necessarily the Worker spelling).

```bash
role plan pi SAKTI_NATIVE_CONFIGURED_PI_DIR="${PI_CODING_AGENT_DIR:?}" SAKTI_ROLE_MODEL="${PI_MODEL:?}"
role plan mistral-vibe SAKTI_NATIVE_CONFIGURED_VIBE_DIR="${VIBE_HOME:?}" SAKTI_ROLE_MODEL="${VIBE_MODEL:?}"
role plan codex SAKTI_NATIVE_CONFIGURED_CODEX_DIR="${CODEX_HOME:-$HOME/.codex}" SAKTI_ROLE_MODEL="${CODEX_MODEL:?}" SAKTI_ROLE_OPTION="reasoning_effort=${CODEX_LEVEL:-low}"
review pi "${PI_MODEL:?}"
review mistral-vibe "${VIBE_MODEL:?}"
SAKTI_LIVE_VERIFY_INSTALL=installed SAKTI_LIVE_VERIFY_OPTION="reasoning_effort=${CODEX_LEVEL:-low}" review codex "${CODEX_MODEL:?}"

# Negative controls only; require typed rejection without a provider prompt.
role plan antigravity
role verify antigravity

# Explicit worker selections; SETTINGS is the stopped Worker Settings root.
role worker pi SAKTI_NATIVE_CONFIGURED_PI_DIR="${PI_CODING_AGENT_DIR:?}" SAKTI_NATIVE_PI_MODEL="${PI_MODEL:?}" SAKTI_NATIVE_PI_LEVEL="${PI_LEVEL:?}"
role worker mistral-vibe SAKTI_NATIVE_CONFIGURED_VIBE_DIR="${VIBE_HOME:?}" SAKTI_NATIVE_VIBE_MODEL="${VIBE_MODEL:?}" SAKTI_NATIVE_VIBE_LEVEL="${VIBE_LEVEL:?}"
role worker antigravity SAKTI_NATIVE_SETTINGS_ROOT="${SETTINGS:?}" SAKTI_NATIVE_ANTIGRAVITY_MODEL="${ANTIGRAVITY_MODEL:?}" SAKTI_NATIVE_ANTIGRAVITY_LEVEL="${AGY_LEVEL:?}"
role worker codex SAKTI_ROLE_CODEX_SOURCE=installed SAKTI_NATIVE_CONFIGURED_CODEX_DIR="${CODEX_HOME:?}" SAKTI_NATIVE_CODEX_MODEL="${CODEX_MODEL:?}" SAKTI_NATIVE_CODEX_LEVEL="${CODEX_LEVEL:?}"
# Rerun without codex anywhere on trusted PATH to exercise managed fallback:
role worker codex SAKTI_ROLE_CODEX_SOURCE=managed SAKTI_NATIVE_CONFIGURED_CODEX_DIR="${CODEX_HOME:?}" SAKTI_NATIVE_CODEX_MODEL="${CODEX_MODEL:?}" SAKTI_NATIVE_CODEX_LEVEL="${CODEX_LEVEL:?}"
```

For clean continuation, worktree/credential changes and both interruption
cuts, also use the corresponding configured-provider matrix commands above.
The AGY managed slot can authorize a fresh Full Access operation, not production
native resume. Report only role, provider, installed/managed source, exact
runtime versions (record the installed CLI version separately), typed outcome
and blocker. Never publish paths, logs, prompts, replies, keys or native IDs.
The four policy rejections are **not** successful model executions. If cleanup
reports an unresolved scope, use only the original locked Host's recovery on
that private fixture; preserve receipts until the owned process is reaped.

### Pi reviewer: exact Kei case

Use a dedicated declarative Pi profile with access to `kei/glm-5.3-flash`,
managed pi-acp 0.0.36 in the stopped test Host, and trusted Pi 0.99.0 and
Node on PATH. This is an explicit, potentially billable check. Do not run
with unrelated API keys, custom hooks or ambient overrides.

For the full Mission workflow, put trusted Pi 0.99.0 and Node on PATH and run
the opt-in test below. It installs managed pi-acp in a disposable Host. Pi
proposes the references and reads a pinned implementation file during Verify.
The test approves the draft and uses controlled workers for the Build.

```bash
nix develop .#cargo -c env -u CARGO \
  PI_CODING_AGENT_DIR="${PI_CODING_AGENT_DIR:?}" \
  SAKTI_LIVE_PI_MODEL="${PI_MODEL:?}" \
  cargo test --locked -p sakti-host --test two_project_mission_lifecycle \
  live_pi_proposes_references_and_reads_the_reviewed_commit -- --ignored --exact --nocapture
```

Set `SAKTI_LIVE_PI_VERIFY_MODEL` to use a different configured model for Verify.
The full workflow passed with `kei/muse-ember` for both roles.

To isolate Specify with one pinned reference, use the managed install from
a stopped test Host. Debug logs record tool readiness, request receipt,
validation and acknowledgment. They omit request arguments and file contents.

```bash
nix develop .#cargo -c env -u CARGO \
  PI_CODING_AGENT_DIR="${PI_CODING_AGENT_DIR:?}" SAKTI_LIVE_PI_MODEL="${PI_MODEL:?}" \
  SAKTI_LIVE_PI_INSTALL="${INSTALL_ROOT:?}/harnesses/pi" \
  RUST_LOG=info,sakti_host::toolkits=debug,sakti_host::harnesses=debug \
  cargo test --locked -p sakti-host --test agent_toolkits \
  stock_pi_proposes_one_specify_reference -- --ignored --exact --nocapture
```

To run the focused reviewer check:

```bash
nix develop .#cargo -c env -u CARGO -u SAKTI_VIBE_ACP_BIN -u SAKTI_PI_ACP_BIN \
  -u OPENAI_API_KEY -u ANTHROPIC_API_KEY -u MISTRAL_API_KEY -u GEMINI_API_KEY -u OPENROUTER_API_KEY \
  PI_CODING_AGENT_DIR="${PI_CODING_AGENT_DIR:?}" SAKTI_LIVE_VERIFY_AGENT=pi \
  SAKTI_LIVE_VERIFY_MODEL=kei/glm-5.3-flash SAKTI_LIVE_VERIFY_INSTALL="${INSTALL_ROOT:?}/harnesses/pi" \
  cargo test --locked -p sakti-host --bin sakti-host \
  missions::verify::tests::live_independent_verify -- --ignored --exact --nocapture
```

Set `SAKTI_LIVE_VERIFY_COMPARISON=inline` or `snapshot` in the test environment
to compare the same prepared review with inline evidence or with the single
`read_review_file` grant. The snapshot case requires the verdict to include a
marker that is available through the file read.

The focused reviewer defaults to an empty cwd, no history, no tools or MCP,
and a fresh `session/new`. [pi-acp 0.0.36](https://raw.githubusercontent.com/svkozak/pi-acp/v0.0.36/src/acp/session.ts)
streams text and thought separately; normal completion waits for
`agent_settled`, not a low-level `turn_end` or `agent_end`. Only matching
assistant text enters the 32 KiB transcript. The Host requires nonblank
output and the prompt's own `end_turn`. The frame wait is 45 s by default.
Pi turns with a Host tool grant can use the remaining portion of the fixed
180 s exchange deadline. A timeout discards the partial answer and does not
retry the turn.

The synthetic `isolated_pi_verify` case splits one exact attribution
(`\n\n— Kei Inference · @KeiInferenceBot`) across ACP frames after a valid
object. Before normalization this is trailing non-JSON at both the adapter
and independent transcript checks, even on clean completion. Only a queued
Pi `kei/` selection can remove that one literal suffix for these two parses.
The raw byte limit and transcript, exact typed object, Project membership and
safe evidence checks stand. Extra prose, wrong provider, unexpected fields,
unsafe evidence, model drift, oversized output and `max_tokens` never pass.
The timeout fixture injects an explicit deadline result without waiting.

This reproduces a failure shape, not an authenticated replay of a past
response. Success requires exactly one dispatched review, `selection_matches`,
`verdict_json` or `verdict_with_kei_attribution`, and a persisted `passed` or
`findings` verdict. Keep only the emitted summary; a `non_json` shape with
`harness_timeout` is distinct from a completed `invalid_response`. Never
export the disposable database, partial answer, prompt or provider logs.

### Antigravity: fresh Worker only

Use a dedicated Google account with Gemini API access. Configure the managed
**Antigravity / Google** key in Sakti Worker Settings, stop that Host and set
`SETTINGS` to its canonical data root. A desktop login, ambient key or Pi
Google slot does not qualify. Choose the exact model and `thought_level`
offered to that account in AGY ACP 1.5.29. On the isolated Linux login above:

```bash
nix develop .#cargo -c env -u CARGO SAKTI_ROLE_LIVE=1 SAKTI_ROLE=worker \
  SAKTI_ROLE_AGENT=antigravity SAKTI_NATIVE_SETTINGS_ROOT="${SETTINGS:?}" \
  SAKTI_NATIVE_ANTIGRAVITY_MODEL="${ANTIGRAVITY_MODEL:?}" SAKTI_NATIVE_ANTIGRAVITY_LEVEL="${AGY_LEVEL:?}" \
  cargo test --locked -p sakti-host --test native_resume_conformance \
  real_host_agent_role -- --ignored --exact --nocapture
```

* `antigravity_google_slot_missing`: the approved slot is absent. Check metadata
  before download; reopen safely when provisioning. Unsafe paths, failed
  authentication and unavailable auth checks are separate failures.
* `antigravity_policy_unsupported`: the exact Full Access native-with-Host-bridge
  mode, restart/permission contract or ACP policy did not hold.
* `antigravity_model_unavailable` and `antigravity_thought_level_unavailable`:
  selected value absent, invalid or not acknowledged in the real pre-prompt
  ACP configuration. A Google credential check does not enumerate ACP models.
  The fixture uses only closed event names from this single operation and
  only for `not_dispatched` failures. Ambiguous outcomes keep their actual code.

Resume All releases a parked fixture operation, not a saved AGY session.
A clean fresh ACK requires reaping, identical selection and checkout, and
**no** native dispatch/boundary. Production enrollment still requires verified
remote identity and clean, same-session restart evidence.

### Codex: two separate claims

The normal Host entry check requires one fresh operation, one clean native
boundary matching operation/attempt/provider/Git pin, and a reaped scope.
Use `SAKTI_ROLE_CODEX_SOURCE=installed` with no managed install, or `managed`
with no `codex` on PATH. The registry ACP pin is not an installed CLI version.
The ignored crash-cut Host additionally uses test-only hold/cut seams and
provider-stage observations to prove continuity and interruption behavior;
it cannot substitute for a shipping-binary run.

The first managed `protocol_error` was not reproduced live. Static inspection
found a separate timing gap: a sparse rate-limit notification could arrive
after prompt write but before the `turn/start` response. The
[0.174.0](https://raw.githubusercontent.com/openai/codex/rust-v0.174.0/codex-rs/app-server-protocol/schema/json/v2/AccountRateLimitsUpdatedNotification.json)
and [0.176.0](https://raw.githubusercontent.com/openai/codex/rust-v0.176.0/codex-rs/app-server-protocol/schema/json/v2/AccountRateLimitsUpdatedNotification.json)
schemas define this notification. `sparse_account_metadata_can_race_` covers
that window and rejects requests, errors, foreign scope and malformed envelopes.
It does not establish causality for the historical failure. For a new failure
record source, typed code, dispatch/reaped status and presence of output only.
Never automatically resubmit a possible dispatch.

### Codex cutover: live single-Project acceptance

Use a new **private disposable root per run**, a clean throwaway single-commit
main repository and the authorized non-production ChatGPT profile above.
Require the systemd backend. Record the actual installed version and source
locally. Repeat with Codex absent from trusted PATH and install the pinned
managed runtime through Host Settings. Run the role and restart commands
above for each supported source; unavailable controls are a blocker, not a pass.

With the ordinary production Host and UI, choose explicit Codex Plan, Worker
(Full Access) and independent Verify settings and validated model/effort.
Create one Project, one Mission and one Work Slice. Ask for one deterministic
file change and one commit. Confirm Codex Plan stages the proposal through
Sakti MCP and Independent Verify reads the pinned candidate. Confirm the
Worker tool family from rollout evidence. Compare exact Git contents with
the approved specification. Record
the expected Worker commit locally and finish the Worker if needed. Wait for
independent Verify to pass, inspect its pinned review and approve Merge
yourself. Record the approved merged OID. Never seed SQL or accept mock peers.

Run this read-only check at Done, stop the Host normally, restart it with the
same data and account and run again with the new loopback port and unchanged
IDs. It never approves, launches or stops anything. It deliberately requires
one straight-through native Worker dispatch and one immutable reviewer binding.

~~~bash
SAKTI_CODEX_MISSION_LIVE=1 python3 -I apps/host/tests/native_resume_conformance_fixtures/codex_mission.py "$DATA" "$REPO" "$PORT" "$MID" "$WORKER_OID" "$MERGED_OID"
~~~

Run the concurrent interrupt, real descendant test and crash cuts separately.
This checker verifies persisted outcome and publication evidence. The
disposable driver additionally exercises the installed CLI, approves each
fixture transition through the Host API, and confirms native Plan resume.

~~~bash
nix develop .#cargo -c env SAKTI_CODEX_MISSION_LIVE=1 \
  python3 -I apps/host/tests/native_resume_conformance_fixtures/codex_mission_drive.py
~~~
