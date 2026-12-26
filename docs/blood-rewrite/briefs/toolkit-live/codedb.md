# CodeDB scanner

| Artifact | What to use |
| --- | --- |
| `apps/host-blood/src/toolkits/codemode/codedb.blood` | Implement `CodeDbBackend.query(CodeDbQuery)` in a new `codedb_backend.blood`. The existing request service owns mount validation and response fencing. |
| `apps/host/src/toolkits/codedb/{backend,view,scope,isolation,protocol}.rs` | Reproduce pin validation, isolated view, local index lifecycle and bounded process protocol. |
| `nix/package.nix` | The pinned `SAKTI_CODEDB_BIN` is Host configuration. Never resolve a scanner inside a Worktree. |

Own `codemode/codedb_backend.blood` and `codemode/__test__/codedb_backend_tests.blood`.
Run the pinned scanner against a scoped projection and private index state.
Keep real repository contents, Git metadata and foreign Projects outside the
scanner's authority except for the validated projection. Bound staging,
execution time, output and index lifetime. Reuse an index only within its
verified stamp. Map cold, unavailable and stale outcomes to `CodeDbError`.
Check the Rust projection's `.gitignore`, `.codedbignore` and `CACHEDIR.TAG`
rules and response path rewriting. A valid pin does not prove the backing
tree contents. Materialize or verify the exact pinned tree before indexing.
Report hooks needed to bind Worker and pinned roles. Use a fake scanner for
framing and one real pinned scanner fixture for project-local results.
