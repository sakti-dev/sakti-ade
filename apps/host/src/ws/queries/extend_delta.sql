UPDATE chat_stream_events SET last_seq = :last_seq, envelope = :envelope
WHERE scope = :scope AND conversation = :conversation AND seq = :seq
