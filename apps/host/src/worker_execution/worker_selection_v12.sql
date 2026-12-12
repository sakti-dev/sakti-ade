-- Applied in the Host's IMMEDIATE migration transaction. Do not rewrite v11
-- rows: grants and receipts retain their original attempt and selection bytes.
CREATE TRIGGER worker_selection_immutable
BEFORE UPDATE OF attempt_id,selection_json ON worker_control
WHEN OLD.attempt_id IS NOT NEW.attempt_id OR OLD.selection_json IS NOT NEW.selection_json
BEGIN
    SELECT RAISE(ABORT,'immutable Worker selection');
END;

DROP VIEW worker_live_actions;
CREATE VIEW worker_live_actions AS
SELECT p.* FROM worker_action_requests p
JOIN worker_runs r ON r.operation_id=p.operation_id AND r.attempt_id=p.attempt_id
JOIN worker_control k ON k.attempt_id=p.attempt_id
JOIN lifecycle_worker_attempts w ON w.attempt_id=p.attempt_id
JOIN lifecycle_current_workers x ON x.attempt_id=w.attempt_id AND x.build_id=w.build_id
    AND x.slice_id=w.slice_id AND x.project_id=w.project_id
JOIN slice_attempts a ON a.attempt_id=w.attempt_id AND a.build_id=w.build_id
    AND a.project_id=w.project_id AND a.slice_id=w.slice_id
JOIN lifecycle_state s ON s.build_id=w.build_id
JOIN worker_modes m ON m.build_id=w.build_id
JOIN build_authorizations b ON b.build_id=w.build_id
JOIN mission_approvals user ON user.mission_id=b.mission_id
WHERE p.disposition='open' AND r.reaped=0 AND r.dispatch='dispatched'
    AND r.process_group IS NOT NULL AND r.generation=w.version
    AND w.state='running' AND a.state='prepared' AND k.intent IS NULL
    AND p.mode=m.mode AND p.mode=w.permission_mode AND k.checkpoint IS p.checkpoint
    AND k.selection_json=p.selection_json
    -- Recheck the accepted declaration, not an approval for another attempt.
    -- Preserve exact legacy provenance. An explicit choice never inherits it.
    AND EXISTS (
        SELECT 1 FROM (
            SELECT j.value AS decl
              FROM slice_generations g, json_each(g.graph,'$.slices') j
             WHERE g.build_id=w.build_id AND g.state='ready'
            UNION ALL
            SELECT j.value
              FROM lifecycle_rework e, json_each(e.graph_json) j
             WHERE e.build_id=w.build_id AND e.round<=s.round
        )
        WHERE json_extract(decl,'$.id')=w.slice_id
          AND json_extract(decl,'$.project_id')=w.project_id
          AND (
            (json_type(decl,'$.worker') IS NULL AND k.selection_json=user.selection_json)
            OR (json_type(decl,'$.worker')='object'
                AND json_type(k.selection_json,'$.profile_id')='null'
                AND json_extract(k.selection_json,'$.configuration.agent_id')=
                    json_extract(decl,'$.worker.agent_id')
                AND json_type(k.selection_json,'$.configuration.model')=
                    json_type(decl,'$.worker.model')
                AND json_extract(k.selection_json,'$.configuration.model') IS
                    json_extract(decl,'$.worker.model')
                AND json_type(decl,'$.worker.options')='object'
                AND json_type(k.selection_json,'$.configuration.options')='object'
                AND NOT EXISTS (
                    SELECT key,type,value FROM json_each(decl,'$.worker.options')
                    EXCEPT
                    SELECT key,type,value FROM json_each(k.selection_json,'$.configuration.options')
                )
                AND NOT EXISTS (
                    SELECT key,type,value FROM json_each(k.selection_json,'$.configuration.options')
                    EXCEPT
                    SELECT key,type,value FROM json_each(decl,'$.worker.options')
                )
            )
          )
    )
    AND w.path=p.path AND a.path=p.path AND w.directory_id=p.directory_id
    AND a.directory_id=p.directory_id AND w.base_commit=p.base_commit
    AND a.base_commit=p.base_commit AND w.branch=p.branch AND a.branch=p.branch
    AND s.phase='build' AND s.round=p.round AND s.version=p.phase_version
    AND s.resume_required=0 AND NOT EXISTS (
        SELECT 1 FROM lifecycle_integrations i WHERE i.build_id=w.build_id AND i.slice_id=w.slice_id
    );
