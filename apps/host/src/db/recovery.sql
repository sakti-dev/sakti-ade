-- Runs under the Host lock after Reylo has verified the schema.

INSERT OR IGNORE INTO lifecycle_state(build_id,phase,round,version)
    SELECT build_id,'build',1,1 FROM mission_delivery_gate WHERE build_id IS NOT NULL;

WITH required AS (
    SELECT build_id, json_extract(slice.value,'$.id') AS slice_id
    FROM slice_generations, json_each(graph,'$.slices') AS slice
    WHERE state='ready'
    UNION ALL
    SELECT build_id, json_extract(slice.value,'$.id')
    FROM lifecycle_rework, json_each(graph_json) AS slice
)
UPDATE lifecycle_state SET resume_required=1,version=version+1
WHERE resume_required=0 AND (
    EXISTS(SELECT 1 FROM lifecycle_worker_attempts w WHERE w.build_id=lifecycle_state.build_id
       AND w.state IN ('starting','running','pausing','interrupted'))
    OR EXISTS(SELECT 1 FROM wi_operations i WHERE i.build_id=lifecycle_state.build_id
       AND i.state IN ('checking','applying','recovering'))
    OR EXISTS(SELECT 1 FROM verify_runs v JOIN lifecycle_reviews r USING(review_id)
       WHERE r.build_id=lifecycle_state.build_id AND v.state IN ('queued','running'))
    OR (phase='build' AND blocker IS NULL AND review_id IS NULL
        AND EXISTS(SELECT 1 FROM required WHERE required.build_id=lifecycle_state.build_id)
        AND NOT EXISTS(
            SELECT 1 FROM required
            WHERE required.build_id=lifecycle_state.build_id AND NOT EXISTS(
                SELECT 1 FROM lifecycle_integrations i
                JOIN lifecycle_current_workers w USING(build_id,slice_id,project_id,attempt_id)
                WHERE i.build_id=required.build_id AND i.slice_id=required.slice_id
            )
        )
    )
);

UPDATE worker_leader_notices SET state='uncertain' WHERE state='dispatching';
UPDATE slice_generations SET state='interrupted',error_code='host_interrupted'
WHERE state='planning';
UPDATE mission_preparations SET state='failed' WHERE state='running';

-- Neither a missing reply nor a checkpoint from an earlier turn proves that
-- the interrupted prompt was never accepted. Preserve its partial transcript.
UPDATE project_onboarding SET document=json_set(document,'$.state','failed',
    '$.restart_interrupted',json('true'),'$.notice',
    'Host restarted during this turn. Send a new message to continue with the saved draft.')
WHERE json_extract(document,'$.state')='running';

UPDATE assessment_attempts SET state='unknown' WHERE state IN ('reserved','running');
SELECT id,parent,kind,mission,seal,selection,cwd_identity,active FROM assessment_sessions LIMIT 0;
SELECT id,session,previous,state,witness,partial,submission,checkpoint,position,continuity FROM assessment_attempts LIMIT 0;
SELECT parent,attempt,result FROM assessment_advisories LIMIT 0;

UPDATE toolkit_leader_turns SET state='interrupted',error_code='host_interrupted'
WHERE state='running';

-- Recovery runs under the Host startup lock. A death mid-stream is a gap, not success.
INSERT INTO context_raw_events(operation_id,seq,event)
SELECT o.operation_id,coalesce(max(e.seq),0)+1,
 json_object('seq',coalesce(max(e.seq),0)+1,'observed_ms',max(1,unixepoch()*1000),
 'channel','adapter','direction',NULL,'kind','capture_gap','label','Host interrupted capture',
 'script_id',NULL,'call_id',NULL,'payload',NULL,'redacted',json('false'),'truncated',json('false'))
FROM context_raw_operations o LEFT JOIN context_raw_events e USING(operation_id)
WHERE o.closed=0 GROUP BY o.operation_id HAVING coalesce(max(e.seq),0)<4096;
UPDATE context_raw_operations SET closed=1 WHERE closed=0;

UPDATE lifecycle_state SET resume_required=1,version=version+1
WHERE phase='build' AND resume_required=0 AND EXISTS(
    SELECT 1 FROM leader_adjustments j WHERE j.build_id=lifecycle_state.build_id
      AND j.state='holding' AND j.expected_version=lifecycle_state.version);

UPDATE conversation_context_tools SET status='interrupted' WHERE status='running';
