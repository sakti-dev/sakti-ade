# Mission file references

Status: proposed for review.

Specify can use documents from the user's workflow as the approved inputs for
Build and Verify. Sakti remembers which files were selected and the exact
contents the user approved. A Mission can include files from several Projects.

## Example layout

One Mission adds export support across an API and a desktop app. The API uses
OpenSpec. The desktop team keeps its design in its normal docs directory. They
also want a shared note about how the two repos interact. In this example
`SAKTI_HOST_DATA_DIR` is set to `~/.sakti`.

```text
api/                                  # API Project checkout
└── openspec/changes/add-export/
    ├── specs/export/spec.md           # Acceptance criteria
    └── tasks.md                       # Workflow-owned checklist

desktop/                              # Desktop Project checkout
└── docs/export-ui.md                  # Desktop design

~/.sakti/                              # Configured Host data directory
├── host.sqlite3                      # Approved reference list for both Projects
└── missions/<mission-id>/            # Optional readable exports
    └── specification/revisions/3/
        ├── references.json            # Exported on request
        └── cross-repo-notes.md         # Optional readable copy of shared context
```

The OpenSpec files stay in the change directory used by that workflow.
[OpenSpec change layout](https://github.com/Fission-AI/OpenSpec/blob/main/docs/concepts.md#changes)

Sakti can use the same model for a Spec Kit feature or a single Markdown file.
Workflow files follow their own Git conventions, including normal commits.
Shared context is stored with the Mission. A Project can still use
`.agents/missions/<mission-id>/` for optional checkout-local context excluded
from Git. Both worktrees can run without that directory.

## What Sakti stores

SQLite holds the authoritative reference list on the specification revision.
Each entry records a reference ID, its purpose, its source, and how to read
its approved version. A Project source uses the registered Project ID and
an exact repo-relative path. A Mission source uses a logical document name.
The Host saves approved uncommitted files and shared notes as immutable
snapshots alongside the revision records.

An approved revision works directly from SQLite. On request, Sakti can
export that revision as `references.json` under the Host's revision
directory. Project IDs and hashes in this example are abbreviated.

```json
{
  "schema_version": 1,
  "mission_id": "<mission-id>",
  "specification_revision": 3,
  "references": [
    {
      "id": "export-requirements",
      "source": {
        "kind": "project",
        "project_id": "api",
        "path": "openspec/changes/add-export/specs/export/spec.md"
      },
      "purpose": "acceptance_criteria",
      "version": { "kind": "git", "commit": "<api-commit>" }
    },
    {
      "id": "desktop-design",
      "source": {
        "kind": "project",
        "project_id": "desktop",
        "path": "docs/export-ui.md"
      },
      "purpose": "implementation_plan",
      "version": { "kind": "snapshot", "sha256": "<approved-content-hash>" }
    },
    {
      "id": "cross-repo-context",
      "source": { "kind": "mission", "name": "cross-repo-notes.md" },
      "purpose": "context",
      "version": { "kind": "snapshot", "sha256": "<approved-content-hash>" }
    }
  ]
}
```

The index is for inspection and external tools. Build and Verify receive
their references directly from the Host. Editing the index has no effect
on approval, execution, or sync.

## Organization sync

Sync uses structured records through an organization API. The local Host
continues to use SQLite. Neither the database file nor the optional JSON
export participates in synchronization.

- **First release.** Share stable Project identities, Mission membership,
  and Mission status with authorized organization members. Each Host maps
  shared Project IDs to its own registered checkouts. Checkout paths,
  worktrees, credentials, and unapproved drafts stay on the originating Host.
- **Shared execution later.** Share approved revision records and reference
  metadata when teammates need to Build or Verify the same Mission. A
  committed reference carries the shared Project ID, repo-relative path, and
  exact commit. The receiving Host needs access to that Git object before it
  can run the Mission. For an approved uncommitted file or Mission note,
  share the exact snapshot bytes with authorized members, or require that
  the file be committed and available before sharing that revision. A hash
  alone cannot supply the bytes. Treat a missing commit or snapshot as
  unavailable input before dispatch.

Test that two Hosts with different checkout paths see the same shared
Project and Mission status. When shared execution is added, test that both
Hosts resolve the same references and that a Host missing required content
cannot start the attempt.

## How a Mission uses the references

1. **Specify.** The user or Leader attaches exact files from participating
   Projects or adds shared Mission context, then assigns each file's purpose.
   Sakti previews the resolved contents.
   For a committed version it records the immutable commit and path. For
   working-copy edits or uncommitted files it saves the exact reviewed bytes
   as a private snapshot. Approval applies to the previewed revision, with
   the references sealed alongside the rest of the specification. A changed
   reference list requires another preview and approval.
2. **Build.** The Host passes the approved requirements and applicable
   references with the Work Slice. It resolves the contents or exposes an
   attempt-scoped reader keyed by reference ID. A reference to another
   Project can supply shared requirements without extending the Worker's
   write access. Neither Worker needs to know the Host's data directory or
   read the index itself. The approved snapshot is readable even when Git did not
   put the original uncommitted file in the new Build worktree. If the
   workflow needs the original file at its normal path to run its own
   commands, it should be committed on the selected starting history.
3. **Verify.** Each attempt gets the full approved reference list, including
   shared context, plus the exact implementation commits and diff from all
   participating Projects. If Build edits
   an approved spec path, the edit appears as implementation evidence. It
   cannot replace the criterion used to judge that Build. The Host persists
   the verdict. A workflow may choose a file for publishing a readable
   report if it wants one.

A mutable checklist is a useful distinction. Workers can update checkboxes in
`tasks.md` through their normal workflow. If a checklist also contains required
work, attach its approved version and keep working progress separate from the
approval. Changes to what the user has agreed to still require approval.

## How the agent reads a reference

The Host gives the agent the reference ID, label and purpose with its
instructions. Small approved documents can arrive inline. An adapter with
Host tool support can expose a read operation such as
`read_reference({ "id": "export-requirements" })`.

- The Host resolves the ID against the approved revision and the current
  attempt's allowed reference set. Committed content comes from the exact Git
  object. Snapshot content comes from Host storage and is checked against
  its recorded digest.
- The reader accepts IDs only. During attachment the Host checks Project
  membership, exact relative paths and regular text files for Project sources,
  and Mission ownership for shared context. Both sources have size limits.
  Missing or unreadable required content produces a visible error. The
  current file is never a fallback for an unavailable approved version.
- An adapter without Host tools gets required references inline within its
  context budget. If the required set cannot fit, the Host reports the
  problem before dispatch. Reading an arbitrary source file at the reviewed
  implementation commit remains a separate Verify capability.

## Implementation order

The worktree layout change targets fresh Missions on a current Host.
Migrating pre-release Mission records and worktrees is outside its acceptance
criteria. Restart and recovery tests use Missions created by the current code.

1. Add references to Specify revisions and approval. Test committed files,
   snapshots, approval races, and Project scope.
2. Resolve approved references through Build and Verify. Test a changed or
   deleted live file, a repo-external symlink, and a multi-Project Mission.
   Confirm that Build can edit its working copy while Verify uses the
   original approved criteria.
3. Make checkout-local artifacts opt-in. Update the Build,
   integration, and Verify checks that currently rely on fixed projections
   as part of the same change. Run a fresh two-Project Mission through Build,
   Verify, Host restart and merge using workflow-owned paths with no export
   or local artifact directory. Add the revision-scoped JSON export when
   external tooling needs it.
4. Add organization sync for Projects and Mission status. Follow with
   approved revision and snapshot sync when cross-Host execution is needed.

Useful starting points are the existing
[Specify and Build contract](../architecture/specify-build-adapters.md),
[Host data notes](../architecture/data.md), and
[Mission lifecycle glossary](../../.agents/references/GLOSSARY.md).
