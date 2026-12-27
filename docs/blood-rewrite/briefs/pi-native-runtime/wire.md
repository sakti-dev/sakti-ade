# Native Pi JSONL transport

Rust reference: `apps/host/src/harnesses/providers/pi/wire.rs` (`Budget`,
`send`, `error`) and `apps/host/src/harnesses/providers/pi/session.rs` (`Rpc`).
Blood starter: `apps/host-blood/src/harnesses/providers/pi/wire.blood`. The starter
accounts for incoming frames and newline bytes. Preserve the exact byte and
frame limits, including for a line that never receives a delimiter.
Keep Pi provider transport and process code under `src/harnesses/providers/pi/`
to mirror the Rust Host.

Use a disposable fake subprocess to verify fragmented frames, EOF, malformed
JSON and mismatched response identities. A Pi response matches all three
fields: `type=response`, the issued request ID and the command name.
Keep process lifecycle, model/profile pinning, and role scheduling separate
from the framing implementation.

The Rust framing implementation depends on async Tokio I/O. The initial
budget translation is a direct adaptation to Blood rather than a typed
translation of that I/O loop.
