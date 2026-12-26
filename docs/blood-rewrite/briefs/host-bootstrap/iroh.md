# Persistent local Iroh endpoint

| Artifact | What to use |
| --- | --- |
| [Shared interface](README.md) | Startup fields and ownership order. |
| `apps/host-blood/iroh/src/main.rs::bind` | Existing supported ALPNs, local bind and relay policy. |
| `apps/host-blood/iroh/Cargo.toml` | Pinned Iroh 1.7 crate. |

Own `apps/host-blood/iroh/src/endpoint_identity.rs` and colocated Rust
tests. Expose `pub(crate) fn load_or_create(root: &std::path::Path) ->
anyhow::Result<iroh::SecretKey>`. The caller holds the data-root guard.
Use Iroh public key-generation and serialization/loading APIs. Store the
identity in a private regular file with atomic durable initialization.
Reject corrupt or unsafe files without changing the identity silently.
Confirm same ID on reopen and different IDs for independent roots.
Keep startup output free of secret material. Coordinator adds the key to
the endpoint builder and verifies restart/reconnect using the public
client and existing cursor semantics. No edits to main.rs or E2E.
