# Discovery metadata parity

Own `apps/host-blood/src/toolkits/codemode/discovery.blood` and its focused
tests. Use the existing `discovery_json` and `discover` as the in-place
starter. Compare the current result to
`apps/host/src/toolkits/codemode/{declarations,port}.rs` and use Rust's
current public discovery path to select a concrete metadata gap to close.
Preserve grant exclusion, declaration order and alias checks. Compare exact
reply shape. Keep changes within the assigned module. Parent builds and
runs headless tests. Follow AGENTS.md and report the reference and remaining
differences. No commit.

## Verified reference difference

Rust's supervisor supplies `Role-specific Host bindings.` and
`Use the exact granted signatures.` for a role namespace with no explicit
declaration. Blood's live Worker helper supplied an empty summary and
null guide for `script` and `worker`. Preserve explicit definitions
such as Git. The Toolkit Iroh fixture now checks the `script` namespace
via `tool_search({query:'script.manage'})` in a granted Worker turn.
Individual tool descriptions, schemas and renderer metadata remain
separate follow-ups.
