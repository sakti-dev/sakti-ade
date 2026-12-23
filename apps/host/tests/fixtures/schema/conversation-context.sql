CREATE TABLE IF NOT EXISTS conversation_context_inputs (
    ordinal INTEGER PRIMARY KEY,
    operation_id TEXT NOT NULL,
    purpose TEXT NOT NULL,
    captured_ms INTEGER NOT NULL,
    selection TEXT NOT NULL CHECK(json_valid(selection)),
    effective_model TEXT,
    instructions TEXT,
    input TEXT CHECK(input IS NULL OR json_valid(input)),
    usage TEXT CHECK(usage IS NULL OR json_valid(usage))
) STRICT;
CREATE INDEX IF NOT EXISTS conversation_context_operation
    ON conversation_context_inputs(operation_id, ordinal);

CREATE TABLE IF NOT EXISTS conversation_context_tools (
    ordinal INTEGER PRIMARY KEY,
    input_ordinal INTEGER NOT NULL REFERENCES conversation_context_inputs(ordinal) ON DELETE CASCADE,
    tool TEXT NOT NULL,
    started_ms INTEGER NOT NULL,
    ended_ms INTEGER,
    arguments TEXT CHECK(arguments IS NULL OR json_valid(arguments)),
    result TEXT CHECK(result IS NULL OR json_valid(result)),
    status TEXT NOT NULL CHECK(status IN ('running', 'completed', 'failed', 'interrupted'))
) STRICT;
CREATE INDEX IF NOT EXISTS conversation_context_tool_history
    ON conversation_context_tools(input_ordinal, ordinal);

-- Optional one-to-one metadata. Old capture rows and their tool ordinals are not rewritten.
CREATE TABLE IF NOT EXISTS conversation_context_delivery (
    input_ordinal INTEGER PRIMARY KEY REFERENCES conversation_context_inputs(ordinal) ON DELETE CASCADE,
    instruction_delivery TEXT NOT NULL CHECK(instruction_delivery IN ('native','fallback_initial','fallback_refresh','retained')),
    instruction_refresh_reason TEXT CHECK(instruction_refresh_reason IN ('instructions_changed','compaction_event','context_drop')),
    session_transition TEXT NOT NULL CHECK(session_transition IN ('started','replacement','continued'))
) STRICT;

-- Raw observations are separate from legacy prepared/capture rows; no history backfill.
CREATE TABLE IF NOT EXISTS context_raw_operations (
  operation_id TEXT PRIMARY KEY, runtime TEXT NOT NULL CHECK(runtime IN ('pi','codex','mistral-vibe')),
  closed INTEGER NOT NULL DEFAULT 0 CHECK(closed IN (0,1))
) STRICT;
CREATE TABLE IF NOT EXISTS context_raw_events (
  operation_id TEXT NOT NULL REFERENCES context_raw_operations(operation_id),
  seq INTEGER NOT NULL CHECK(seq BETWEEN 1 AND 4096),
  event TEXT NOT NULL CHECK(json_valid(event)), PRIMARY KEY(operation_id,seq)
) STRICT;
-- This installer runs under the Host startup lock. A death mid-stream is a gap, not success.
INSERT INTO context_raw_events(operation_id,seq,event)
SELECT o.operation_id,coalesce(max(e.seq),0)+1,
 json_object('seq',coalesce(max(e.seq),0)+1,'observed_ms',max(1,unixepoch()*1000),
 'channel','adapter','direction',NULL,'kind','capture_gap','label','Host interrupted capture',
 'script_id',NULL,'call_id',NULL,'payload',NULL,'redacted',json('false'),'truncated',json('false'))
FROM context_raw_operations o LEFT JOIN context_raw_events e USING(operation_id)
WHERE o.closed=0 GROUP BY o.operation_id HAVING coalesce(max(e.seq),0)<4096;
UPDATE context_raw_operations SET closed=1 WHERE closed=0;
