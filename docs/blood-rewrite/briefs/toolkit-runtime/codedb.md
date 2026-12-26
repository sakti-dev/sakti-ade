# Scoped CodeDB

- Rust reference `apps/host/src/toolkits/codedb/{binding,scope,view,protocol,backend}.rs`.
- Own `apps/host-blood/src/toolkits/codemode/codedb.blood` and
  adjacent tests. Keep external process startup behind a service
  the parent can bind to the pinned environment.

Port scoped CodeDB read requests, discovery metadata and the mount
or pin proof required by the Rust service. Use a fake backend and
real disposable Projects. Verify a granted Project query, an unknown
operation, rejection outside scope and no fallback to a different
Project or working tree. Keep unimplemented indexing behavior visible
in the handoff. Type translation was unsuitable for the backend
process, scope and wire orchestration.
