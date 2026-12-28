# Verify pinned commit and diff evidence

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/missions/verify/pinned_evidence.blood` | In-place authority input and Project selector. Add `inspect_pinned_review_commit` and `inspect_pinned_review_diff` here. |
| `apps/host/src/missions/verify/codemode.rs` | Port the output and restrictions of `inspect_commit`, `inspect_diff`, and `git_pinned`. |
| `apps/host-blood/src/missions/verify/multi_verify.blood` | Existing Verify candidate setup. Integration will issue pins and revalidate the review. Keep its dispatcher out of this slice. |
| `apps/host-blood/src/toolkits/workspace/git_evidence.blood` | Reuse bounded Git execution and safe argument handling where it fits the two-commit read. |

Own the new module and adjacent focused tests. Read the exact target and
candidate OIDs on each call. Preserve Rust's Project selector, literal
path handling, policy filtering, output fields and caps. Return the exact
encoded JSON and byte cost needed by the dispatcher's shared budget.
Test the target-relative candidate with an unrelated checkout change, an
explicit denied path, an empty diff, and omitted/foreign Project selectors.

The initial Blood types and selector are the starter. The remaining
behavior is Git subprocess, path policy and serialized evidence. Use
direct Blood implementation against the Rust functions. The integration
owner supplies the Verify grant, current review fence, evidence budget
and E2E. Follow the shared worker guide.
