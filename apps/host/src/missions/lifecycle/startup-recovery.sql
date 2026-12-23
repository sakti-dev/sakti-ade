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
