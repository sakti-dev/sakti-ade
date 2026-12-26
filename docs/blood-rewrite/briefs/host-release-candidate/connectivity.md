# Direct and relay transport

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/iroh/src/peer_policy.rs` | Existing PeerPolicy and address report; maintain loopback default. |
| `apps/host-blood/iroh/src/subscription.rs` | Per-stream cursor and bounded writes. Keep ABI intact. |
| `apps/host-blood/tests/iroh_peers.py` | Parent's cross-process request and subscription check. |
| `apps/host-blood/iroh/Cargo.toml` | Pinned Iroh, existing native APIs. |

Own peer_policy and a new relay fixture or focused test module. Parent owns
main.rs and cross-process E2E. Provide a repeatable isolated relay path using
the pinned Iroh stack. Direct mode uses a supplied reachable socket; relay
mode must be exercisable without a direct address. Configure both client
and server through the existing CLI/env contract where possible. Send the
parent the exact config and call signatures for any new hook. Verify
authenticated peer allowlist and both ALPNs in each mode. Prove the
observed path was relay, and that reconnect can dial after the original
connection drops. No changes to Iroh's cryptographic protections. No public
relay or external machine required for unit checks. Keep one-loopback
coverage and report whether isolated network or distinct machines ran.

## Parent relay acceptance

With the Host library built, run:

```sh
nix develop -c forge build --locked -p sakti-iroh-spike --example relay_fixture --jobs 2
nix develop -c python3 apps/host-blood/tests/iroh_peers.py \
  --relay-fixture target/debug/examples/relay_fixture \
  target/debug/sakti-iroh-spike apps/host-blood/target/libhost_blood.so
```

The Host and probe dial through the private relay with direct transports
disabled. The subscriber disconnects after applying an event and dials
again with that sequence as its cursor.
