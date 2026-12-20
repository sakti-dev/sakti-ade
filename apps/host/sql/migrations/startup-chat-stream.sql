CREATE TABLE IF NOT EXISTS chat_stream_events(
    scope TEXT NOT NULL,
    conversation TEXT NOT NULL,
    turn TEXT NOT NULL,
    seq INTEGER NOT NULL,
    last_seq INTEGER NOT NULL,
    envelope TEXT NOT NULL,
    PRIMARY KEY(scope,conversation,seq)
);

CREATE INDEX IF NOT EXISTS chat_stream_events_turn
    ON chat_stream_events(scope,conversation,turn,seq);
