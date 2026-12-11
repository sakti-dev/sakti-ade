# Data and specifications

The scaffold health probe is stateless. The planned product puts durable conversations, Projects, Missions, approvals, work attempts, and per-repository merge results in SQLite owned by the Host. The Client will reload the current state when it connects.

## Mission specifications

The Host will keep the canonical Markdown specification under its application data directory at `missions/<mission-id>/`. On Build approval, it will project the applicable shared contract and repository-specific instructions into each Mission worktree at `.agents/missions/<slug>/`. Users and external agents can read these copies with normal editor and filesystem tools.

Edits to the canonical specification go through the Mission. A newly approved revision refreshes the worktree copies. The generated Markdown is local context by default, excluded from normal repository changes. Users can explicitly include documentation they intend to publish with the code.

## Electron archive

The first Rust release starts with a fresh data directory. The Electron application's original data remains separate and readable with the archived implementation. Users register their existing repositories on the new Host. The archive branch `old` preserves the Electron source and the earlier design decisions in `old:docs/adr/`.
