SELECT seq, envelope FROM (
    SELECT seq, envelope, turn, last_seq
    FROM chat_stream_events WHERE scope = :scope AND conversation = :conversation
    ORDER BY seq DESC LIMIT 1
)
WHERE turn = :turn AND last_seq = :previous_seq
