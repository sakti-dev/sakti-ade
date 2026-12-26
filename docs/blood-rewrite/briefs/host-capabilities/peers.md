# Iroh Peer Connectivity

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/iroh/src/main.rs` | Reference bind_with_identity, startup, accepted Connection, and request/subscription ALPNs. Parent owns edits. |
| `apps/host-blood/iroh/src/endpoint_identity.rs` | Reuse the existing device identity. |
| `apps/host-blood/iroh/Cargo.toml` | Use the pinned Iroh library. |

Own new iroh/src/peer_policy.rs. Define PeerPolicy with a default LocalOnly mode
and explicit Remote mode. Remote configuration requires a nonempty allowlist
of Iroh EndpointIds, explicit SocketAddr bind, and optional configured relay URL.
Reject invalid or incomplete remote configuration. LocalOnly preserves current
loopback behavior. Remote admission uses the authenticated connection endpoint
ID on both ALPNs before reading application traffic. Use Iroh's existing APIs
for endpoint identity and relay behavior. Expose parsing, bind configuration,
address reporting and admission seams for parent integration before editing
any shared file. Use a test-local peer and relay where feasible. First focused
tests cover defaults, failure on invalid configuration and known/unknown
authenticated peer IDs. No standalone auth protocol or cryptographic changes.
The parent owns real cross-process acceptance and startup wiring.
