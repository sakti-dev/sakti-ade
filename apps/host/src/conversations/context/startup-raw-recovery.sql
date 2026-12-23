-- Recovery runs under the Host startup lock. A death mid-stream is a gap, not success.
INSERT INTO context_raw_events(operation_id,seq,event)
SELECT o.operation_id,coalesce(max(e.seq),0)+1,
 json_object('seq',coalesce(max(e.seq),0)+1,'observed_ms',max(1,unixepoch()*1000),
 'channel','adapter','direction',NULL,'kind','capture_gap','label','Host interrupted capture',
 'script_id',NULL,'call_id',NULL,'payload',NULL,'redacted',json('false'),'truncated',json('false'))
FROM context_raw_operations o LEFT JOIN context_raw_events e USING(operation_id)
WHERE o.closed=0 GROUP BY o.operation_id HAVING coalesce(max(e.seq),0)<4096;
UPDATE context_raw_operations SET closed=1 WHERE closed=0;
