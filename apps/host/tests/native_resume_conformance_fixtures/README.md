# Worker native restart conformance

Local Linux acceptance only. This run downloads the managed adapters, performs
real authentication checks, and may incur provider charges. Use a dedicated
test user, disposable provider credentials, a trusted toolchain and network,
and an isolated machine with no other sensitive work. Full Access is real.
Do not run this on ordinary CI. A normal test run only checks the six pins.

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
