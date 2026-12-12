# Four-runtime ACP baseline

The archived reference is branch old at b9c0b0d in ../sakti-code-old. Built-in
Vibe/Antigravity dialect behavior and generic registry installation are useful
behavior/test sources; do not assume the archive has dedicated Codex/Pi adapters.

The primary [ACP registry](https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json)
was checked when preparing this batch. `contracts/agents/registry-baseline.json`
captures its four relevant entries and their distribution details:

| Sakti ID | Registry ID | Observed version | Distribution |
| --- | --- | --- | --- |
| codex | codex-acp | 2.14.0 | pinned npm bridge |
| pi | pi-acp | 0.0.36 | pinned npm bridge plus native Pi prerequisite |
| mistral-vibe | mistral-vibe | 3.2.1 | platform binaries; preserve existing managed uv installation |
| antigravity | antigravity-acp | 1.5.29 | platform binaries with registry-specified args |

The [Codex bridge README at v2.14.0](https://github.com/agentclientprotocol/codex-acp/blob/v2.14.0/README.md)
says it wraps Codex App Server and includes a compatible Codex dependency. Its
[session options contract](https://github.com/agentclientprotocol/codex-acp/blob/v2.14.0/docs/session-options.md)
requires capability negotiation and checking actual effective values: unsupported
initial choices may be ignored. Sakti must reject unintended substitutions.

The [Pi bridge README at v0.0.36](https://github.com/svkozak/pi-acp/blob/v0.0.36/README.md)
describes stdio ACP backed by a native Pi RPC subprocess, Node22+ and compatible
Pi/provider setup prerequisites. Pi executes tools locally, without ACP filesystem
or terminal delegation. ACP request denial is not an enforcement mechanism for
those local tools. Validate a provider-side tool restriction before dispatch.
The provider's native history mapping must not become Sakti's conversation authority.

This snapshot is a reproducible baseline, not a permanent assertion of latest
versions. New releases require reviewed manifest changes and compatibility tests.
No runtime is downloaded, installed or authenticated by preparing these handoffs.
