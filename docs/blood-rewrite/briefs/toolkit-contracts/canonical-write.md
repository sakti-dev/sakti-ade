# Canonical write

| Artifact | Work |
| --- | --- |
| `apps/host-blood/src/toolkits/workspace/canonical_write.blood` | Keep `canonical_write_args` and the result record. Implement create/replace with a path and content. |
| `apps/host/src/toolkits/workspace/fs.rs` | Match the `write` branch and `persist`, including creation result and existing file mode. |
| `apps/host-blood/src/toolkits/workspace/files.blood` | Own shared Files changes only if needed for safe persistence. Preserve legacy compare-and-swap behavior and stale mount refusal. |

Use the Host-bound Project. Update the session snapshot from written
content after success so later hashline calls can refer to it. Cover
creation, overwrite, permission preservation, refused paths, byte count
and zero-length content. The starter directly represents the Rust wire
shape and uses the existing Blood path guard. No typed input for the
filesystem seam. Parent owns dispatch, approval and Iroh.
