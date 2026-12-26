# Code Mode discovery

- Rust reference `apps/host/src/toolkits/codemode/{catalog,declarations,port,roles}.rs`.
- Blood owner paths `apps/host-blood/src/toolkits/codemode/{catalog,discovery}.blood`
  and adjacent tests. Coordinate any shared runtime bindings with the parent.
- Selector source and typed reports are in
  `.scratch/blood-rewrite/toolkit-parity/`. Use `valid_discovery_selector` in `discovery.blood`.

Expose discovery for the tools issued by the turn grant, including
namespace and schema metadata, and preserve existing JavaScript bindings.
Check Rust's `tool_search` and `tool_call` argument boundaries.
Refuse selectors or target calls outside the active grant and reject
ambiguous JavaScript aliases for distinct names. First check grants
one namespaced tool and refuses discovery and calls for another tool.
Then cover duplicate declaration, alias collisions, and stable ordering.
