# Web fetch and Bash receipts

Baseline `e022892b`. Read AGENTS.md and the [worker guide](../README.md).
The parent owns build verification, Host bindings, packaging and Iroh
acceptance. Each lane owns the listed source and focused tests. Test
public tools with fake ACP, disposable Worktrees and controlled helper
responses that never require a real internet endpoint.

- [Native web transport and reader](web-reader.md)
- [Blood web tool and result projection](web-tool.md)
- [Bash command and filter receipts](bash-filter.md)
- [Bash output retention](bash-spool.md)
