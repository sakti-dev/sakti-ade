# Toolkit runtime and persistence

Base `f3c59d10`. Read [AGENTS.md](../../../../AGENTS.md) and the
[shared worker guidance](../README.md). Coordinate shared compilation
with the parent. The parent owns entry points, migration files, and
headless acceptance. Use disposable projects and fake ACP. Keep the
scope, tools and permission mode Host-issued.

| Lane | Brief |
| --- | --- |
| Code Mode approvals | [approvals.md](approvals.md) |
| Overflow artifacts | [overflow.md](overflow.md) |
| Scoped Bash | [bash.md](bash.md) |
| Scoped CodeDB | [codedb.md](codedb.md) |

Use narrow services that can be verified independently. Report the
tool names and layers the parent must wire, focused checks and any
remaining Rust behaviors. Read the [port map](../../MAP.md) for the
rest of the full Toolkit port.
