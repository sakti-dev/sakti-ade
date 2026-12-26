# HTTPS relay and cross-machine harness

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/iroh/src/peer_policy.rs` | Existing direct and relay-only authenticated admission. |
| `apps/host-blood/iroh/examples/relay_fixture.rs` | Extend the local fixture with TLS using standard Iroh/rustls APIs. |
| `apps/host-blood/tests/iroh_peers.py` | Parent integration baseline. |

Own the native relay fixture and a focused transport test or cross-machine
test helper. Coordinate Cargo.lock with parent. Preserve ordinary
certificate verification using a test trust root. Use established library
APIs with no changes to cryptographic protections. Prove the path is
relay-only, allowed and denied IDs behave on both ALPNs, and a reconnect
resumes from the last applied cursor. Support externally supplied direct
and HTTPS relay addresses in the harness. No second machine is currently
linked. Use isolated Linux network namespaces for local integration and
report the distinction. Parent owns final process-level E2E and main.rs.
No suitable Blood translation candidate for the native transport/lifecycle.

## Two-machine acceptance

Use the same built probe on both machines. On the client, create a
disposable identity with `sakti-iroh-spike --peer-id "$work/allowed"`.
Copy only the printed endpoint ID to the Host allowlist. On the Host,
generate the activity journal with
`iroh_cross_machine.py "$probe" --write-fixture "$work/activity.json"`
and set `SAKTI_BLOOD_CHAT_FIXTURE` to that path.

Start the Host with a reachable bind address in remote mode. On the
client, save its `host_started` JSON line as `startup.json` and run:

```sh
python3 apps/host-blood/tests/iroh_cross_machine.py "$probe" \
  --server-startup startup.json --allowed-dir "$work/allowed"
```

Repeat with a reachable HTTPS relay and a relay-only Host. For a local
test CA, pass the Host's DER trust root to the client with
`--trust-root "$work/relay.der"`. Keep the certificate name or address
the same on both machines. If the Host advertises an address different
from the reachable direct socket, pass `--direct-address` in direct mode.
The client makes an independent unlisted peer and checks both ALPNs,
then disconnects after the first frame and reconnects from its cursor.

## Docker simulation

With the probe, Blood library, and relay fixture built, run:

```sh
nix develop -c env PYTHONDONTWRITEBYTECODE=1 python3 \
  apps/host-blood/tests/iroh_docker.py \
  target/debug/sakti-iroh-spike apps/host-blood/target/libhost_blood.so \
  target/debug/examples/relay_fixture
```

The harness creates a temporary empty image and internal networks. The
Host and client share one network for direct mode. In relay-only mode,
the HTTPS relay joins both networks and the endpoints share neither.
The harness removes its containers, image and networks when it exits.
