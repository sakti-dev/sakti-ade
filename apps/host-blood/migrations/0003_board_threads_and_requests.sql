-- Mission Board v2: threads, explicit replies, wake control, dedupe keys on
-- board_steers, and stateful board_requests for guaranteed reply/receipt/failure.

ALTER TABLE board_posts ADD COLUMN thread_id INTEGER;
ALTER TABLE board_posts ADD COLUMN in_reply_to INTEGER;
ALTER TABLE board_posts ADD COLUMN expect_reply INTEGER NOT NULL DEFAULT 0 CHECK(expect_reply IN (0,1));
ALTER TABLE board_posts ADD COLUMN wake INTEGER NOT NULL DEFAULT 0 CHECK(wake IN (0,1));

CREATE INDEX IF NOT EXISTS board_posts_thread
    ON board_posts(build_id, thread_id, seq);
CREATE INDEX IF NOT EXISTS board_posts_kind_seq
    ON board_posts(build_id, kind, seq);

CREATE TABLE IF NOT EXISTS board_steers_v2 (
    seq          INTEGER PRIMARY KEY,
    build_id     TEXT NOT NULL,
    attempt_id   TEXT NOT NULL,
    generation   INTEGER NOT NULL CHECK(generation >= 0),
    steer_kind   TEXT NOT NULL DEFAULT 'post' CHECK(steer_kind IN ('post','receipt','failure')),
    dedupe_key   TEXT NOT NULL,
    max_post_seq INTEGER NOT NULL DEFAULT 0,
    payload      TEXT NOT NULL,
    state        TEXT NOT NULL CHECK(state IN ('queued','delivered','dropped')),
    created_ms   INTEGER NOT NULL,
    delivered_ms INTEGER,
    UNIQUE(attempt_id, dedupe_key)
) STRICT;

INSERT OR IGNORE INTO board_steers_v2(
    seq,build_id,attempt_id,generation,steer_kind,dedupe_key,max_post_seq,payload,state,created_ms,delivered_ms)
SELECT seq,build_id,attempt_id,generation,'post','post:' || max_post_seq,max_post_seq,payload,state,created_ms,delivered_ms
FROM board_steers;

DROP TABLE board_steers;
ALTER TABLE board_steers_v2 RENAME TO board_steers;
CREATE INDEX IF NOT EXISTS board_steers_pending
    ON board_steers(attempt_id, state, seq);

CREATE TABLE IF NOT EXISTS board_requests (
    request_seq        INTEGER NOT NULL,
    build_id           TEXT NOT NULL,
    asker_role         TEXT NOT NULL CHECK(asker_role IN ('leader','worker')),
    asker_id           TEXT NOT NULL,
    asker_slice_id     TEXT,
    target_role        TEXT NOT NULL CHECK(target_role IN ('leader','worker')),
    target_id          TEXT NOT NULL,
    target_attempt_id  TEXT,
    delivered_turn_id  TEXT,
    wake_retry_count   INTEGER NOT NULL DEFAULT 0 CHECK(wake_retry_count >= 0),
    state              TEXT NOT NULL CHECK(state IN ('open','replied','receipt','failed')),
    answer_seq         INTEGER,
    reason             TEXT,
    created_ms         INTEGER NOT NULL,
    settled_ms         INTEGER,
    PRIMARY KEY(request_seq, target_role, target_id)
) STRICT;

CREATE INDEX IF NOT EXISTS board_requests_open_target
    ON board_requests(build_id, target_role, target_id, state);
CREATE INDEX IF NOT EXISTS board_requests_open_asker
    ON board_requests(build_id, asker_role, asker_id, state);
