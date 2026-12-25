# Scoped workspace tools: binding handoff

Implementation: [`apps/host-blood/src/toolkits/workspace/`](../../../../apps/host-blood/src/toolkits/workspace/).
Shared contract: [contract.blood](../../../../apps/host-blood/src/toolkits/workspace/contract.blood)
(owned by integration; unchanged by this lane).

This lane implements [`Files.Host`](../../../../apps/host-blood/src/toolkits/workspace/files.blood), the
only place `workspace.read_text`, `workspace.search_text`, and `workspace.write_text` are served,
plus the [`paths`](../../../../apps/host-blood/src/toolkits/workspace/paths.blood) policy all three share.
The JSON dispatch itself belongs to the integration owner's scoped dispatcher; the shapes below
are what this lane verified and what a dispatcher should emit.

## Grant requirements

`Access.mount(scope, project_id)` is the Host's decision, not the script's:

- `scope` comes from the provider turn, never from tool arguments.
- `StaleAttempt` means the scope does not describe the active Mission attempt.
- `UnknownProject` means the Project is not the Mission's Project.
- `Mount.can_write` must hold the turn's write grant. A read-only grant refuses every write
  before the path is looked at.

## Bounds

| Name | Value | Used by |
| --- | --- | --- |
| `MAX_READ_BYTES` | 1 MiB | `read_text` |
| `MAX_WRITE_BYTES` | 1 MiB | `write_text` |
| `MAX_PATH_BYTES` | 1 KiB | `read_text`, `write_text` |
| `MAX_QUERY_BYTES` | 4 KiB | `search_text` |
| `MAX_SEARCH_FILE_BYTES` | 1 MiB | `search_text` (larger files are skipped, not failed) |
| `MAX_SEARCH_MATCHES` | 1024 | `search_text` (`LimitExceeded`, never a silent truncation) |
| `MAX_SEARCH_FILES` / `MAX_SEARCH_ENTRIES` | 4096 / 30000 | `search_text` |
| `MAX_SEARCH_BYTES` | 32 MiB inspected | `search_text` |
| `MAX_SEARCH_DEPTH` | 64 | `search_text` |

## Failure shape

Every failure is one reply with `ok: false` and

```json
{"code": "conflict", "message": "The file no longer has the contents the call expected. Read it again and retry with the current contents."}
```

`code` is `Error.code` and `message` is `Error.message` in
[files.blood](../../../../apps/host-blood/src/toolkits/workspace/files.blood); both are exhaustive over the
contract's `Error`, so a new variant is a compile error until a code and a sentence exist.

| `code` | When |
| --- | --- |
| `stale_attempt` | the turn is not the active Mission attempt |
| `unknown_project` | the Mission does not grant that Project |
| `invalid_path` | absolute path, `..`, `.`, empty or doubled component, NUL, a `.git` component, or a path that resolves outside the mount (including through a symbolic link) |
| `not_found` | the leaf, or the write's parent directory, does not exist |
| `forbidden` | read-only grant for a write; the entry is not a regular single-link file; the bytes are not UTF-8 text; an empty search query |
| `limit_exceeded` | a byte, match, entry, or depth bound above was hit |
| `conflict` | a write's `previous` does not match the current contents, the file exists for a creation-only write, the file is missing for an expected-contents write, or the path was re-pointed between the check and the effect |
| `unavailable` | filesystem I/O failure, or a mount root that no longer resolves to a directory |

## `workspace.read_text`

JavaScript binding: `workspace_read_text`

```json
{"project": "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", "path": "src/AGENTS.md"}
```

- `project`: the Project ID as the turn named it. A dispatcher should refuse unknown members
  instead of ignoring them, matching `onboarding.ready`'s strict arguments.
- `path`: a relative path of plain names inside the granted worktree.

Success (`ok: true`):

```json
{"path": "src/AGENTS.md", "bytes": 42, "text": "…"}
```

`path` echoes the requested spelling; the Host never reports the canonical Host path. The text is
the whole file, so a caller needs no offset or line protocol. A binary file, a directory, a
multiply-linked file, or a file over `MAX_READ_BYTES` is a failure, never a partial answer.

## `workspace.search_text`

JavaScript binding: `workspace_search_text`

```json
{"project": "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", "query": "needle"}
```

Success (`ok: true`):

```json
{"paths": ["a/deep/z.txt", "a/dup.txt", "b.md"]}
```

- Content search across the worktree, not a filename search.
- `paths` are worktree-relative, deduplicated, and sorted, so repeated calls answer the same
  order.
- `.git` is skipped whole. Symbolic links are never followed and never reported, so a link out of
  the mount neither reads nor confirms its target.
- Binary files, files over `MAX_SEARCH_FILE_BYTES`, and multiply-linked files are skipped.
- An empty or over-long query is refused. A bound trip fails the call with `limit_exceeded`
  rather than returning a truncated list.

## `workspace.write_text`

JavaScript binding: `workspace_write_text`

```json
{"project": "…", "path": "docs/spec.md", "text": "# Spec\n", "previous": "# Draft\n"}
```

- `text`: the complete new contents. `\0` or over `MAX_WRITE_BYTES` is refused.
- `previous`: optional. Absent means creation only (the file must not exist). Present means the
  file must currently hold exactly those bytes. The Rust `write` tool calls the same idea
  `content`; this binding says `text` to match `Files.write_text`.
- The parent directory must already exist as a directory; this binding never creates
  intermediate directories. (The Rust `write` tool does; report if Specify needs it.)

Success (`ok: true`), matching the Rust `write` result:

```json
{"path": "docs/spec.md", "bytes_written": 9, "created": false}
```

A stale `previous`, a read-only grant, a replaced path, or a parent that is not a directory leaves
the target byte-for-byte unchanged. The write itself is a sibling temporary file plus `rename`
(`std.sys.Fs.write_atomic`), so a failure never leaves a partial file or a leftover temporary
sibling.

## Filesystem API limits for race-safe containment

`std.sys.Fs` (Blood 0.0.23) exposes only path-addressed operations. The containment rule this
lane implements is therefore *resolve, verify, act by path*, and the following are real limits,
not oversights:

1. **No descriptor-relative mutation.** There is no `openat`/`openat2(RESOLVE_BENEATH)`,
   `renameat`, or dirfd-relative create, so `write_atomic` names the target's parent directory
   again when it creates the temporary file. A concurrent process that can rename entries inside
   the mount could, in principle, swap that directory for a symlink between the final
   `std.path.resolve` and the `rename`. The Rust Host closes this with a pinned root FD plus
   `openat2(BENEATH | NO_SYMLINKS)`; Blood cannot. Mitigations here: the path is resolved and
   containment-checked twice (before the content comparison and again immediately before the
   effect), the parent and leaf are `lstat`ed at use time, and a re-pointed path is refused with
   `conflict`.
2. **`read_regular_bounded_nofollow` only refuses a link at the final component.** Symlinked
   parent directories are traversed by the OS. Canonical resolution catches an escaping link
   before the read, but the same resolve-to-open window applies.
3. **No atomic compare-and-swap.** The previous-contents comparison is a read followed by a
   rename; there is no `RENAME_EXCHANGE` or expected-inode check. Two writers that both hold the
   same `previous` can both pass the check, and the second rename wins. The Rust Host has the same
   shape, with a per-path in-process lock that this single-host slice does not yet need.
4. **Hard links alias inodes outside the mount.** `stat.nlink > 1` is refused for read, search,
   and as a write's expected target, because a second name for the same inode may sit outside the
   grant. `nlink == 0` (virtual layers) is treated as unknown rather than as a single link.
5. **`std.path.resolve` folds missing trailing components.** That is what lets a not-yet-created
   leaf be resolved and containment-checked without a second existence walk, but it means the
   resolved path is a prediction for that component; the `lstat` at use time is the authority.

## Contract gaps to track

- `Error` has no binary/not-text variant; a binary target is reported as `forbidden`. If the
  Client should distinguish "not text" from "read-only", add a variant (integration owns
  `contract.blood`).
- `Files.search_text` returns only `Vec<str>`, so it cannot report truncation. This lane fails
  with `limit_exceeded` instead of silently truncating; a `truncated` flag would need a result
  type change.
- `Mount` has no field for the Mission or attempt that produced it, so the layer cannot compare a
  grant against the scope itself; the `Access` adapter is the only check, and `write_text` calls it
  twice (once to start, once immediately before the effect).
- Intermediate directory creation is out of scope for this lane; `write_text` requires the parent.

## Tooling retrospective

`ba.py` was not used for this lane. It is not present in this checkout
(`find . -name ba.py` finds nothing), and the brief did not reference it, so there was no
generated or reference-only output to reuse. Everything here was written by hand against the
contract, the Rust toolkit reference under `apps/host/src/toolkits/workspace/`, and the Blood
0.0.23 `std` signatures read through `blood map`/`blood show`. The only mechanical assistance was
`sed`/`perl` in-place fixes for the compiler's own refusals (`needs`/`fails` order, `mut` call
sites, needless clones), each followed by a full `blood test src/toolkits/workspace` run.
