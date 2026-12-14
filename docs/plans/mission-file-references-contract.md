# Mission file references implementation contract

This contract freezes the boundary for two parallel patches. The
[product plan](mission-file-references.md) covers the later worktree layout
and organization sync. This batch runs locally against the existing Host.

## Approved revision storage

Specify owns the only writer. Use this new table in the existing Services
startup transaction. A row represents exactly one reference on an immutable
revision. A legacy revision can have zero rows.

```sql
CREATE TABLE IF NOT EXISTS specify_revision_references (
    mission_id TEXT NOT NULL,
    revision INTEGER NOT NULL,
    ordinal INTEGER NOT NULL CHECK (ordinal BETWEEN 0 AND 7),
    reference_id TEXT NOT NULL,
    metadata_json TEXT NOT NULL,
    content TEXT NOT NULL,
    sha256 TEXT NOT NULL CHECK (length(sha256) = 64),
    PRIMARY KEY (mission_id, revision, reference_id),
    UNIQUE (mission_id, revision, ordinal),
    FOREIGN KEY (mission_id, revision)
        REFERENCES specify_revisions (mission_id, revision) ON DELETE CASCADE
);
```

The exact metadata shape below uses illustrative IDs and hashes.
`metadata_json` never includes the file contents, absolute paths, or
credentials. Both Git and snapshot references retain their exact approved
UTF-8 contents in `content`. The separate `sha256` column is lowercase
SHA-256 of the UTF-8 bytes for every row. For a snapshot it must match
`version.sha256`. For Git the commit and source path retain provenance even
after the original working file changes or disappears.

```ts
type ReferenceSource =
  | { kind: "project"; project_id: string; path: string }
  | { kind: "mission"; name: string };

type ReferenceVersion =
  | { kind: "git"; commit: string }
  | { kind: "snapshot"; sha256: string };

type ReferenceMetadata = {
  id: string;
  source: ReferenceSource;
  purpose: "acceptance_criteria" | "implementation_plan" | "context";
  audience_project_ids: string[];
  version: ReferenceVersion;
};

type ResolvedReference = ReferenceMetadata & { text: string };
```

An empty audience means every Work Slice. Otherwise Build includes the
reference only when the slice's Project ID is in the audience. A reference's
source Project is independent of its audience. Acceptance criteria have an
empty audience so every Work Slice gets the same criteria. Verify receives
all references. Source and audience Project IDs must be approved Mission
members. The table order is the submission order, read by `ordinal`.

Reference IDs use 1–64 ASCII letters, digits, underscores or hyphens.
Project paths use exact slash-delimited relative components, with at most
512 UTF-8 bytes. Reject absolute paths, dot components, traversal, controls,
Git internals and credential-like paths using existing repository policy.
Mission names are single safe components up to 128 bytes. Accept at most eight
references, up to 16 KiB of raw UTF-8 text each, and at most 32 KiB for the
serialized JSON array of resolved references. Reject NUL, unreadable inputs,
binary files, symlinks and nonregular entries. Reject malformed stored
metadata, mismatched IDs, invalid digests and rows outside these limits.

## Specify API

- `PUT /v1/missions/{id}/specification/referenced-revision` creates a fresh
  revision via the existing Specify expected-revision and request-ID rules.
  The body is `{request_id, expected_revision, content, references}`.
  `content` has the existing `SpecificationContent` shape and may be a
  short summary. It does not require the files to be rewritten as Markdown
  projections. Each reference has `id`, `source`, `purpose`,
  `audience_project_ids`, and an `input` in place of `version`.
  `input` is `{kind:"git",commit}`, `{kind:"worktree"}`, or
  `{kind:"text",text}`. Git and worktree inputs require a Project source.
  Text input requires a Mission source. A Git commit is an exact full object
  ID, resolved only from the registered Project. Existing Project and Git
  scope checks apply. A worktree read is from the registered local checkout
  under a verified identity with bounded no-follow reads. Input resolves
  before the short write transaction. Revision creation and reference inserts
  commit together. Exact replay checks the request before touching Git and
  returns the original revision and inputs. Changed payloads conflict.
  Success is `201` or `200` on replay with
  `{specification: SpecificationRevision, references: ResolvedReference[]}`.
- `GET /v1/missions/{id}/specification/revisions/{n}/references` returns
  `{references: ResolvedReference[]}` for preview, including unapproved
  revisions. Use the same Mission/revision visibility and no-store policy as
  the existing Specify API. No stored absolute paths appear in responses.
- Existing approval approves the already recorded revision and bytes. It
  does not reread source files. Reject stale approval using the current gate.
  Existing Markdown-only draft saves and Leader-generated revisions should
  preserve references from the immediate prior revision when present,
  copying frozen rows inside the same transaction. The dedicated PUT replaces
  the list explicitly, including clearing it with an empty list.

## Runtime boundary

The reader selects rows by the authorized Mission ID and exact Build
specification revision, checks the matching `specify_approvals` row when
references exist, and reads the frozen bytes from SQLite. It neither accepts
arbitrary file paths from the model nor registers new tools. The reference
array travels as labeled data under `references` in the established task
payload. Omit that field for zero rows to preserve legacy prompt shapes.
Existing per-runtime and Verify limits still apply to the final payload.
If references cannot be delivered intact, fail before agent prompt dispatch.
Treat their contents as evidence or approved specification material, with
no power to grant tools, permissions, provider changes, or lifecycle actions.

The app-server role gates, snapshot-scoped source reader, optional JSON
exports, worktree artifact removal, and organization sync are outside this
batch. The existing worktree projection stays active until all lifecycle
checks that rely on its identity can move together.
