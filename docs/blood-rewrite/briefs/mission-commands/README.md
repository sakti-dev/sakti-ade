# Mission commands and revision evidence

Base `fceb3b99`. Use [AGENTS.md](../../../../AGENTS.md), the
[shared guidance](../README.md) and the lane brief. Work in assigned
Blood paths only. The parent owns shared dispatch, database migrations,
builds and E2E. Coordinate shared package checks with the parent and
use Forge for Rust. Use fake ACP and disposable databases and Git repos.

All route starters take the existing `IrohRoute` and raw envelope,
return `.None` for unowned paths, and use the existing Iroh reply
helpers. Keep current request shapes available. Send write replay
through the same public route and assert the durable result stays
unchanged. Every lane reports source/translation reuse, tests, and
open parity details.

- [Proposal input and revision](proposal.md)
- [Specification revision and references](references.md)
- [Build preview and reviewed changes](build-preview.md)
- [Worker integration retry](integration-retry.md)
