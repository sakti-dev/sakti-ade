# Scoped workspace tools

Read the [wave boundaries](README.md#integration-boundaries) and
[workspace contract](../../../../apps/host-blood/src/toolkits/workspace/contract.blood).
Own `apps/host-blood/src/toolkits/workspace/` except `contract.blood`. Tests belong
alongside the implementation. Use a fake `Access` and disposable worktrees.

1. Read a bounded text file from an allowed mount. Reject parent or
   absolute paths. Cover stale attempt and unknown Project results.
2. Search bounded text and return relative paths in repeatable order.
   Handle symlinks, binary input, and size limits consistently. Test
   a symlink pointing outside the mount.
3. Write text using the approved mount and expected previous contents.
   A stale value, read-only grant, or replaced path must leave the
   target unchanged. Check parent directories and the file at use time,
   and test that a failed edit leaves no partial file.

Refer to the [Rust workspace toolkit](../../../../apps/host/src/toolkits/workspace/).
Use fixed file operations with no command-execution tool. Hand off the JSON
argument and result shapes for the three bindings. Report any limitation
in the filesystem API that affects race-safe containment.
