SELECT event
FROM context_raw_events
WHERE operation_id = :operation_id AND seq > :after
ORDER BY seq
LIMIT 33
