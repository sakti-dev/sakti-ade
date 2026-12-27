# Rust regex dialect for grep

| Artifact | Work |
| --- | --- |
| `apps/host-blood/src/toolkits/workspace/grep_contract.blood` | Start with `grep_lookaround_prefix`. Add a Rust-compatible rejection pass for grammar divergences that can be identified reliably. |
| `apps/host-blood/src/toolkits/workspace/scan.blood` | Wire the pass at `scan_grep_matcher` before compiling the original regex so it covers live and pinned trees. Do not change scan wire types. |
| `apps/host/src/toolkits/workspace/scan.rs` | Compare `RegexBuilder` and `regex::escape` for error mapping, literal mode, inline flags and limits. |

Check the pinned engines before choosing cases. Reject lookaround and
backreferences as Rust does, preserve escaped metacharacters and character
classes, and account for inline flags and comments. Establish Rust's actual
grammar for stacked quantifiers before deciding whether to reject them. Add
focused acceptance and refusal examples. Keep the bounded matcher and
report any syntax or Unicode divergences that remain.
