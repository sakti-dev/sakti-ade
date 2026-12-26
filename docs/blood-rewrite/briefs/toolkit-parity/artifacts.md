# Code Mode artifact reads

- Rust reference `apps/host/src/toolkits/codemode/artifacts_http.rs`
  and the read portions of `apps/host/src/toolkits/codemode/store/`.
- Blood owner module `apps/host-blood/src/toolkits/codemode/artifacts.blood`,
  the `transport/codemode_artifacts_wire.blood` starter and adjacent tests.

Port the artifact read contract on the normal Iroh entry point.
Use the existing Rust-written persistence layout and identify any
Blood-owned artifacts that should become readable by the same route.
Preserve size bounds and ownership. First check reads one durable
artifact after reopen and refuses missing records, foreign ownership
or malformed paths. Report writing and lifecycle dependencies
separately so they can be integrated with turn supervision.
