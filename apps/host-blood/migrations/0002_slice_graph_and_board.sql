-- Normalized slice dependency graph and Mission Board tables.

CREATE TABLE IF NOT EXISTS slice_dependencies (
    build_id      TEXT NOT NULL,
    slice_id      TEXT NOT NULL,
    depends_on_id TEXT NOT NULL,
    PRIMARY KEY(build_id, slice_id, depends_on_id),
    CHECK(slice_id <> depends_on_id)
) STRICT;

CREATE INDEX IF NOT EXISTS slice_dependencies_reverse
    ON slice_dependencies(build_id, depends_on_id, slice_id);

CREATE TABLE IF NOT EXISTS board_posts (
    seq                INTEGER PRIMARY KEY,
    mission_id         TEXT NOT NULL,
    build_id           TEXT NOT NULL,
    author_role        TEXT NOT NULL CHECK(author_role IN ('leader','worker','host')),
    slice_id           TEXT,
    attempt_id         TEXT,
    generation         INTEGER NOT NULL DEFAULT 0 CHECK(generation >= 0),
    integration_commit TEXT,
    kind               TEXT NOT NULL CHECK(kind IN (
                           'discovery','warning','contract_note','blocker','question','decision'
                       )),
    urgent             INTEGER NOT NULL CHECK(urgent IN (0,1)),
    mentions_json      TEXT NOT NULL DEFAULT '[]',
    paths_json         TEXT NOT NULL DEFAULT '[]',
    title              TEXT NOT NULL,
    summary            TEXT NOT NULL,
    details            TEXT NOT NULL DEFAULT '',
    request_id         TEXT NOT NULL,
    created_ms         INTEGER NOT NULL,
    UNIQUE(build_id, request_id)
) STRICT;

CREATE INDEX IF NOT EXISTS board_posts_build_seq
    ON board_posts(build_id, seq);

CREATE TABLE IF NOT EXISTS board_cursors (
    build_id      TEXT NOT NULL,
    reader_kind   TEXT NOT NULL CHECK(reader_kind IN ('leader','attempt')),
    reader_id     TEXT NOT NULL,
    last_seen_seq INTEGER NOT NULL DEFAULT 0,
    last_wake_seq INTEGER NOT NULL DEFAULT 0,
    updated_ms    INTEGER NOT NULL,
    PRIMARY KEY(build_id, reader_kind, reader_id)
) STRICT;

CREATE TABLE IF NOT EXISTS board_steers (
    seq          INTEGER PRIMARY KEY,
    build_id     TEXT NOT NULL,
    attempt_id   TEXT NOT NULL,
    generation   INTEGER NOT NULL CHECK(generation >= 0),
    max_post_seq INTEGER NOT NULL,
    payload      TEXT NOT NULL,
    state        TEXT NOT NULL CHECK(state IN ('queued','delivered','dropped')),
    created_ms   INTEGER NOT NULL,
    delivered_ms INTEGER,
    UNIQUE(attempt_id, max_post_seq)
) STRICT;

CREATE INDEX IF NOT EXISTS board_steers_pending
    ON board_steers(attempt_id, state, seq);
