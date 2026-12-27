# Workspace role and request parity

Baseline `6e10f75b`. Read AGENTS.md and the [worker guide](../README.md).
Each lane owns its listed service code and focused tests. The parent owns
the shared headless fixtures, cross-lane changes and final Iroh checks.
Use disposable Worktrees and fake ACP for acceptance.

- [Restricted scan grant](restricted-scan.md)
- [Canonical Project selectors](project-selector.md)
- [Rust grep syntax](grep-dialect.md)
- [Verify without CodeDB](verify-scan.md)

The starters adapt existing Blood dispatch, except the two small request
validation predicates. The Rust reference uses borrowed mount records,
an external regex parser, and provider-specific services across these
lanes. None provides a useful isolated typed translation for this change.
