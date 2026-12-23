# Data and specifications

The health probe is stateless. The global Plan transcript lives in SQLite owned by the Host. Registered Projects, separate Explorations, agent profiles/preferences, Mission proposals/revisions, approvals, and initial Specify Leader attempts are durable. Build work attempts and merge results remain later milestones.

## Host data directory

The standalone Host uses `~/.sakti/host/` and appends structured events to `~/.sakti/logs/host.ndjson` as well as stderr. An explicit `SAKTI_HOST_DATA_DIR` overrides the Host data path and leaves log capture to the caller. The Host directory contains `host.sqlite3`, `host.lock`, the dedicated Vibe profile `vibe-home/`, and isolated process and session directories such as `plan-cwd/`. Keep `plan-cwd/` free of project files.

The packaged NSH Client keeps its local state in `~/.sakti/client/` and its logs in `~/.sakti/logs/client/`. Development uses separate XDG state. Existing databases stay in their original directories.

The Host data directory and its resolved path must be valid UTF-8 because runtime sessions exchange working directories as JSON strings. The Host takes an exclusive process lock before opening and recovering the database. Do not remove the lock file while a Host could be running. Startup changes any unfinished running turn to interrupted without replaying it. On graceful shutdown the Host signals its Plan worker, terminates and reaps its active ACP child, and waits for the worker before releasing the data lock.

Each accepted turn and assistant chunk is committed before it is returned or observed. One running row is allowed; duplicate requests are resolved before testing for overlap. SQLite operations run off the async workers, and no transaction spans an ACP request. The complete transcript persists, including failed/interrupted partial text. Only the newest contiguous suffix of completed exchanges within 64 KiB of original text goes to a fresh ACP session, with whole pairs intact. Vibe's profile and local session history are not the source of transcript truth.

## SQLite startup

Reylo manages the Host schema under the existing process lock. The binary embeds the schema, migration files, and lock from `apps/host/reylo/`. Reylo applies each pending migration with its history entry in one transaction and checks for schema drift before the Host serves requests.

The Host initializes an empty database from the Reylo baseline. Startup refuses a pre-Reylo database before opening provider sessions. Start with a fresh Sakti data directory for the cutover. After schema verification, the Host enables write-ahead logging under its data lock so readers can continue while another connection commits writes.

The startup recovery transaction parks unfinished work and preserves its history. Reylo's history tracks schema versions.

Generated Reylo queries over SQLx serve Project registration, Captain turns, Agent settings, managed skills, Context Inspector, the chat stream journal, Mission lifecycle, Files and Git views, and script discovery. Code Mode commits the script outcome, scratch-store delta, and overflow receipt in one transaction. Its child tool receipts use SQLx for admission, parallel grouping, and settlement. Approval offers, one-shot decisions, and interruption cleanup also use SQLx. The chat stream persists events before broadcasting them. SQLx records Worker tool activity, claims Leader queue entries, and manages Bash output receipts. Onboarding uses SQLx for status and partial replies. Work Slice and Worker attempt views read from a single SQLite snapshot. All Mission, Worker, runtime-tool, and test persistence runs through SQLx over Reylo-managed SQLite schemas. The Merge journal requests FULL synchronous writes, and read-only views open existing databases.

The Host's `db/` directory holds SQLite connection policy, Reylo startup, and recovery coordination. The recovery coordinator runs feature-owned SQL in the original order within a single write transaction. Conversation activity and Context Inspector queries live under `conversations/`. Code Mode owns its receipt and scratch stores under `toolkits/codemode/store/`. The onboarding outbox uses generated Reylo queries and writes its handoff in the same transaction as completion.

Agents, Captain Code Mode, Vibe continuity, Bash receipt restart, Onboarding Code Mode, Mission registration, Mission Files/Git, Specify, delivery gate, Build preparation, runtime review negotiation, mixed workspace recovery, and current Worker execution, attempt details, and chat fixtures use the embedded production schema. Other isolated tests still use SQL snippets in `apps/host/tests/fixtures/schema/`, including the Worker v10 permission replay, v11 upgrade, and v12 recovery cases that model historical databases.

## Mission specifications

The Host stores the specification, approved reference contents, and Verify verdicts in SQLite. It mirrors specification revisions under `missions/<mission-id>/` in its application data directory. The Host passes pinned references directly to Build and Verify. Workflow-owned files stay at their normal paths in Git.

Build, integration, Verify, and merge use the registered Git worktree identity, commits, and saved approvals. They require no generated files in the checkout and do not create `.agents/missions/` or modify the repository's Git excludes. Edits to the approved specification go through the Mission.

## Electron archive

The first Rust release starts with a fresh data directory. The Electron application's original data remains separate and readable with the archived implementation. Users register their existing repositories on the new Host. The archive branch `old` preserves the Electron source and the earlier design decisions in `old:docs/adr/`.

## Project identity, committed evidence and scope

Registration normalizes the confirmed local checkout with Git. The private deduplication key is its canonical common directory. A linked worktree or path alias returns the first registered UUID, name and root; another clone remains independent. An unavailable registered root, or one resolving to a different root or common directory, is not silently substituted.

Accepted scoped turns create their Exploration and sorted Project membership in the same transaction. Unscoped turns have no Exploration. Membership is stored once in `exploration_projects` and projected into both wire views. Each commit is recorded once before inventory reaches Vibe. Visible chunks and terminal states update the turn and its Exploration atomically. Unresolved commits stay null on failure or interruption, and the recorded Project ID identifies a failed checkout.

The Host alone reads regular tracked text blobs at those recorded commits. An isolated selection session receives only a bounded Project inventory and eligible conversation history. Its private reply can only select exact advertised paths; it is not saved as an answer. A separate answer session receives bounded, labeled evidence, never a checkout root. The full visible transcript is independent of model context: a completed exchange is replayable only when every Project in its saved scope belongs to the current turn.
