# Toolkit parity

The initial lanes below started at `e8c4ed8e`. Before assigning a follow-up,
check the [acceptance evidence](../../TOOLKIT-PARITY.md#acceptance-evidence-for-follow-up-waves)
and [PROGRESS.md](../../PROGRESS.md) for the operation and role in scope.
Read [AGENTS.md](../../../../AGENTS.md) and the
[worker guidance](../README.md). The parent owns shared runtime wiring,
any migrations, and the E2E run. Use fake ACP and disposable repositories.
Coordinate shared Blood checks with the parent and use Forge for Rust.

Verify each tool through the Host-issued grant. Discovery and invocation
must use the same tool identity. Keep omitted capabilities and workspace
scope enforced by the Host for every call. Preserve existing tool aliases
and the restricted Worker permission policy. Report tests and any
remaining roles or runtime dependencies.

| Lane | Brief |
| --- | --- |
| Code Mode discovery and declarations | [discovery.md](discovery.md) |
| Scoped workspace read and scan | [workspace-scan.md](workspace-scan.md) |
| Scoped Git evidence tools | [git-evidence.md](git-evidence.md) |
| Code Mode artifact reads | [artifacts.md](artifacts.md) |

Track the remaining Toolkit families in the [port map](../../MAP.md).
The first four lanes establish discovery and the read surfaces. Bash,
web fetch, CodeDB, approvals, assessment, Leader and subagent continuity
remain part of the full Toolkit port.
