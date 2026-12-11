# Data and specifications

The health probe is stateless. The global Plan transcript lives in SQLite owned by the Host. Projects, Missions, approvals, work attempts, and merge results are later milestones.

## Host data directory

`SAKTI_HOST_DATA_DIR` overrides the location. The Linux default is `$XDG_DATA_HOME/sakti-code` if XDG_DATA_HOME is absolute, or `$HOME/.local/share/sakti-code` otherwise. The directory contains `host.sqlite3`, `host.lock`, the dedicated Vibe profile `vibe-home/`, and the isolated process/session directory `plan-cwd/`. Keep `plan-cwd/` free of project files.

The Host takes an exclusive process lock before opening and recovering the database. Do not remove the lock file while a Host could be running. Startup changes any unfinished running turn to interrupted without replaying it. On graceful shutdown the Host signals its Plan worker, terminates and reaps its active ACP child, and waits for the worker before releasing the data lock.

Each accepted turn and assistant chunk is committed before it is returned or observed. One running row is allowed; duplicate requests are resolved before testing for overlap. SQLite operations run off the async workers, and no transaction spans an ACP request. The complete transcript persists, including failed/interrupted partial text. Only the newest contiguous suffix of completed exchanges within 64 KiB of original text goes to a fresh ACP session, with whole pairs intact. Vibe's profile and local session history are not the source of transcript truth.

## Mission specifications

The Host will keep the canonical Markdown specification under its application data directory at `missions/<mission-id>/`. On Build approval, it will project the applicable shared contract and repository-specific instructions into each Mission worktree at `.agents/missions/<slug>/`. Users and external agents can read these copies with normal editor and filesystem tools.

Edits to the canonical specification go through the Mission. A newly approved revision refreshes the worktree copies. The generated Markdown is local context by default, excluded from normal repository changes. Users can explicitly include documentation they intend to publish with the code.

## Electron archive

The first Rust release starts with a fresh data directory. The Electron application's original data remains separate and readable with the archived implementation. Users register their existing repositories on the new Host. The archive branch `old` preserves the Electron source and the earlier design decisions in `old:docs/adr/`.
