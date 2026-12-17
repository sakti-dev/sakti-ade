# Data and specifications

The health probe is stateless. The global Plan transcript lives in SQLite owned by the Host. Registered Projects, separate Explorations, agent profiles/preferences, Mission proposals/revisions, approvals, and initial Specify Leader attempts are durable. Build work attempts and merge results remain later milestones.

## Host data directory

The standalone Host uses `~/.sakti/host/` and appends structured events to `~/.sakti/logs/host.ndjson` as well as stderr. An explicit `SAKTI_HOST_DATA_DIR` overrides the Host data path and leaves log capture to the caller. The Host directory contains `host.sqlite3`, `host.lock`, the dedicated Vibe profile `vibe-home/`, and isolated process and session directories such as `plan-cwd/`. Keep `plan-cwd/` free of project files.

The packaged NSH Client keeps its local state in `~/.sakti/client/` and its logs in `~/.sakti/logs/client/`. Development uses separate XDG state. Existing databases stay in their original directories.

The Host takes an exclusive process lock before opening and recovering the database. Do not remove the lock file while a Host could be running. Startup changes any unfinished running turn to interrupted without replaying it. On graceful shutdown the Host signals its Plan worker, terminates and reaps its active ACP child, and waits for the worker before releasing the data lock.

Each accepted turn and assistant chunk is committed before it is returned or observed. One running row is allowed; duplicate requests are resolved before testing for overlap. SQLite operations run off the async workers, and no transaction spans an ACP request. The complete transcript persists, including failed/interrupted partial text. Only the newest contiguous suffix of completed exchanges within 64 KiB of original text goes to a fresh ACP session, with whole pairs intact. Vibe's profile and local session history are not the source of transcript truth.

## SQLite startup

The Host embeds SQL from `apps/host/sql/migrations/` at compile time. The order is explicit in `apps/host/src/db/`, not inferred from a directory listing. Runtime queries and recovery decisions stay with their domain owners.

1. Under the process lock, Plan starts an immediate transaction. The Plan migrator accepts versions 0 through 15. It converts a legacy transcript or initializes a new database, then backfills one Exploration per scoped turn at v2. Plan commits the upgrade and interruption recovery together before provider preflight.
2. After preflight, Services starts a **separate** immediate transaction. It applies outstanding steps from v3 through v15. The six v10 batches share one version update. Lifecycle parking, interrupted slice planning and Mission preparation compatibility run before commit, including on a current database. A late failure rolls back this whole second transaction, not the earlier Plan commit.

`db/shared.rs` preserves connection policy per caller. Most stores open an existing file with foreign keys enabled. The Merge journal requests FULL synchronous writes. Read-only views never create a database. Store code still chooses the blocking boundary and transaction mode.

The Verify and Merge fixture lists in `apps/host/tests/fixtures/mission-service-schema-paths.json` are relative to `apps/host`; Verify applies its own schema last. The real-binary upgrade suite instead owns independent frozen historical SQL. Do not update those snapshots to match a new migration.

## Mission specifications

The Host stores the specification, approved reference contents, and Verify verdicts in SQLite. It mirrors specification revisions under `missions/<mission-id>/` in its application data directory. The Host passes pinned references directly to Build and Verify. Workflow-owned files stay at their normal paths in Git.

Build, integration, Verify, and merge use the registered Git worktree identity, commits, and saved approvals. They require no generated files in the checkout and do not create `.agents/missions/` or modify the repository's Git excludes. Edits to the approved specification go through the Mission.

The current Build schema is for fresh Host data. It omits the old projection field without migrating pre-release Build records or deleting files from old worktrees.

## Electron archive

The first Rust release starts with a fresh data directory. The Electron application's original data remains separate and readable with the archived implementation. Users register their existing repositories on the new Host. The archive branch `old` preserves the Electron source and the earlier design decisions in `old:docs/adr/`.

## Project identity, committed evidence and scope

Registration normalizes the confirmed local checkout with Git. The private deduplication key is its canonical common directory. A linked worktree or path alias returns the first registered UUID, name and root; another clone remains independent. An unavailable registered root, or one resolving to a different root or common directory, is not silently substituted.

SQLite migrates the original version-zero transcript through schema 1, adds separate Exploration records at schema 2, Agents storage at schema 3, and Mission storage at schema 4 under the existing process lock. Turn order, exact text, partial replies and errors survive. Accepted scoped turns create their Exploration and sorted Project membership in the same transaction; unscoped turns have no Exploration. Membership is stored once in exploration_projects and projected into both wire views. Each commit is recorded once before inventory reaches Vibe. Visible chunks and terminal states update the turn and its Exploration atomically. Unresolved commits stay null on failure/interruption; a failed Project is identified by its ID.

The Host alone reads regular tracked text blobs at those recorded commits. An isolated selection session receives only a bounded Project inventory and eligible conversation history. Its private reply can only select exact advertised paths; it is not saved as an answer. A separate answer session receives bounded, labeled evidence, never a checkout root. The full visible transcript is independent of model context: a completed exchange is replayable only when every Project in its saved scope belongs to the current turn.
