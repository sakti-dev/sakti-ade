SELECT turn, MIN(seq) AS first
FROM chat_stream_events
WHERE scope = :scope AND conversation = :conversation
GROUP BY turn
HAVING first < :before::integer
ORDER BY first DESC
LIMIT :limit
