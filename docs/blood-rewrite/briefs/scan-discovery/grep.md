# Grep regex parity

| Artifact | Work |
| --- | --- |
| `apps/host-blood/src/toolkits/workspace/grep_contract.blood` | Reuse `grep_context_limit` in Scan.Host. |
| `apps/host-blood/src/toolkits/workspace/scan.blood` | Own the grep matcher and `Scan.Host.grep`. Keep the other scan operations stable. |
| `apps/host/src/toolkits/workspace/scan.rs` | Compare `RegexBuilder`, literal mode, case-insensitive matching, context and truncation. |

Add differential-shaped cases for Unicode, word boundaries, inline flags,
invalid expressions, and line/context paging. Reuse an existing compatible
Blood regex dependency if available within the project. Preserve execution
budgets. Report each remaining Rust regex gap. The starter is a direct
one-line clamp. RegexBuilder depends on the Rust regex crate and this wave
has no standalone typed input for it. Parent owns wire aliases and Iroh.
