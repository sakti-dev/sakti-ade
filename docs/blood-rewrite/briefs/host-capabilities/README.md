# Host capabilities

| Lane | Brief |
| --- | --- |
| Skills end to end | [skills.md](skills.md) |
| Conversation Activity and Reconnect | [activity.md](activity.md) |
| Project Clone | [clone.md](clone.md) |
| Iroh Peer Connectivity | [peers.md](peers.md) |

Base: `6cb68cc3`. Shared checkout. Follow [AGENTS.md](../../../../AGENTS.md)
and the [worker guidance](../README.md). Keep tests focused. The parent owns
public E2E, shared dispatch wiring and the Reylo migration. Only one compiler or
test run at a time in this checkout. Direct Cargo builds/tests are prohibited.
Use Forge for Rust and at most two build and test jobs. No Client edits or live accounts.

The parent ran `python3 .agents/skills/blood-anything/scripts/ba.py translate .scratch/blood-rewrite/host-capabilities/rules.rs .scratch/blood-rewrite/host-capabilities/typed --rustc`
with the pinned Forge-backed driver. All three bodies generated, zero blocked
or driver diagnostics. The generated package passed `blood check`.
No runtime differential comparisons ran. The raw `port.blood` and
`translation.json` are under `.scratch/blood-rewrite/host-capabilities/typed/`.
The typed source holds narrow projections of the cited Rust rules. Existing
libraries and focused tests cover operational behavior. Peer policy and relay
configuration are native Iroh wiring with no suitable Blood translation input.

Report what generated code you kept, which command passed, what slowed down
iteration, and one example that would have helped. Tell the parent which
shared hook or schema migration is required. Leave changes in place.

## Parent acceptance

- Skills: install a fixture through the public route, adopt a separate
  Rust-written installation, then read pinned instructions and one
  supporting file in an eligible agent turn. Reopen the database and
  check stable identity, enablement and receipts.
- Activity: keep a fake ACP turn open while two clients subscribe.
  Disconnect one after a committed frame, resume from its last applied
  sequence, and compare the resulting stream to the healthy subscriber.
  Exercise a slow consumer and verify the healthy stream reaches terminal.
- Clone: drive the public clone route and verify the registered checkout
  survives restart. Use a disposable fixture and also verify a refused
  destination and a failed clone leave the registry intact.
- Peers: launch Host and separate client processes. Verify legacy
  loopback plus remote direct connectivity for an allowed ID, rejection
  on both request and subscription ALPNs for an unlisted ID, and a local
  relay scenario if the pinned Iroh APIs support the fixture.
