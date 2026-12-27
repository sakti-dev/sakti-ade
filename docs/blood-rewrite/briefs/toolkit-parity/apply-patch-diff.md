# Canonical patch diff parity

Own the diff functions in `apps/host-blood/src/toolkits/workspace/canonical_patch.blood`
and the adjacent canonical patch tests. `cp_diff_ops` is the current
implementation starter. Compare its tie breaks and large-input behavior
against `TextDiff::from_lines` in the Rust `crates/apply-patch/src/{file_update,lib}.rs`.
Keep mutation ordering, path admission, snapshot invalidation, context
radius and output cap intact.

Use the exact Rust output for repeated-line fixtures where valid minimal
edit scripts differ. Include a mostly unchanged file whose line count
exceeds the current matrix budget. Preserve a localized hunk without
allocating a matrix proportional to both file lengths. Keep explicit
resource bounds and check truncation at a UTF-8 boundary. The Rust function
delegates the algorithm to `similar`; translating the wrapper with
`ba.py --rustc` would leave a Rust dependency rather than porting the diff.

Follow AGENTS.md. Parent owns integration, compilation, and headless E2E.
