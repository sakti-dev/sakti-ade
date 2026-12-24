SELECT envelope
FROM chat_stream_events
WHERE scope = :scope AND conversation = :conversation AND turn = :turn
ORDER BY seq DESC
