# Canonical Workspace apply_patch

Read AGENTS.md and the shared worker guide. Own the new module and focused
tests. Parent owns Worker dispatch, permissions, integrated acceptance and
any coordinated changes to the legacy structured module.

| Artifact | Work |
| --- | --- |
| `apps/host-blood/src/toolkits/workspace/canonical_patch.blood` | Keep public argument/result records. Complete `canonical_patch_paths` and add `workspace_canonical_patch(scope, project_id, args_json, mut snapshots)`. |
| `apps/host/src/toolkits/workspace/apply_patch.rs` | Match source and destination admission, wire fields, tag invalidation and the 65,536-byte UTF-8 diff cap. |
| `crates/apply-patch/src/{lib,parser,file_update,seek_sequence}.rs` | Match Rust patch framing, ordered hunks, exact/trim/normalized context, EOF matching and missing-newline behavior. Rust commits hunks in input order and an earlier successful mutation survives a later failure. Do not add rollback on the canonical path. |
| `apps/host-blood/src/toolkits/workspace/{structured,canonical_edit,files,hashline_read}.blood` | Reuse the safe path and persistence helpers. Keep the legacy `workspace.apply_patch` API. Coordinate shared changes with parent. |

The ToolDispatcher passes the bound Project separately. Validate every
path before performing writes or deletions, including both move paths.
Prepared writes must preserve established mount boundaries, file type and
mode rules. Preserve reply lists, the move's destination in `modified`,
diff headers, and stale snapshot invalidation after application. If the
Rust parser or diff needs additional work, report the exact remaining
cases. Cover add, update, delete, move, overwrite, context and EOF,
truncation, malformed requests, refused path and partial execution versus
parse refusal. Use isolated focused checks while the parent build runs.
The starter reuses existing Blood validation. A typed translation of the
trait and filesystem boundary was skipped. Report Rust behaviors and
checks proved by each test.
