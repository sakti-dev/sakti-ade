SELECT COALESCE((
    SELECT last_seq FROM chat_stream_events
    WHERE scope = :scope AND conversation = :conversation
    ORDER BY seq DESC LIMIT 1
), 0) AS cursor
