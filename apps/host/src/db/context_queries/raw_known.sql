SELECT CAST(runtime AS TEXT) AS runtime, CAST(typeof(runtime) AS TEXT) AS runtime_type
FROM (
    SELECT json_extract(selection,'$.agent_id') AS runtime FROM conversation_context_inputs WHERE operation_id=:operation_id
    UNION ALL SELECT json_extract(coalesce(m.selection,k.selection_json),'$.configuration.agent_id')
     FROM worker_runs w LEFT JOIN worker_operation_models m USING(operation_id) LEFT JOIN worker_control k ON k.attempt_id=w.attempt_id WHERE w.operation_id=:operation_id
    UNION ALL SELECT json_extract(selection,'$.configuration.agent_id') FROM specify_turns WHERE turn_id=:operation_id
    UNION ALL SELECT json_extract(a.selection_json,'$.configuration.agent_id') FROM mission_attempts m
     JOIN mission_approvals a USING(mission_id) WHERE m.attempt_id=:operation_id
    UNION ALL SELECT json_extract(s.selection_json,'$.configuration.agent_id') FROM plan_turns p
     LEFT JOIN plan_answer_selections s USING(request_id) WHERE p.request_id=:operation_id
    UNION ALL SELECT json_extract(s.selection_json,'$.configuration.agent_id') FROM captain_attempts c
     LEFT JOIN plan_answer_selections s ON s.request_id=c.logical_id WHERE c.attempt_id=:operation_id
    UNION ALL SELECT coalesce(json_extract(n.selection,'$.configuration.agent_id'),json_extract(m.selection_json,'$.configuration.agent_id'))
     FROM verify_runs v LEFT JOIN verify_native_attempts n USING(run_id) LEFT JOIN verify_chat_attempts a USING(run_id)
     LEFT JOIN verify_chat_messages m ON m.ordinal=a.ordinal WHERE v.run_id=:operation_id
    UNION ALL SELECT json_extract(s.selection_json,'$.configuration.agent_id') FROM subagent_attempts a
     JOIN subagent_assignments s USING(child_id) WHERE a.attempt_id=:operation_id
    UNION ALL SELECT json_extract(s.selection,'$.configuration.agent_id') FROM assessment_attempts a
     JOIN assessment_sessions s ON s.id=a.session WHERE a.id=:operation_id
    UNION ALL SELECT json_extract(h.value,'$.selection.configuration.agent_id') FROM project_onboarding o,
     json_each(o.document,'$.history') h WHERE json_extract(h.value,'$.turn_id')=:operation_id OR EXISTS(
     SELECT 1 FROM json_each(h.value,'$.continuation_ids') ids WHERE ids.value=:operation_id)
    UNION ALL SELECT NULL FROM project_onboarding WHERE json_extract(document,'$.attempt')=:operation_id
)
LIMIT 1
