-- A completed Plan turn led to a Mission. The Worker answered a follow-up,
-- then failed on the next one. A later worktree audit parked the Build.
-- No member is eligible for Git, provider work or automatic retry at boot.
BEGIN;
INSERT INTO plan_turns(request_id,status,user_text,assistant_text) VALUES
    ('00000001-1111-4111-8111-111111111111','completed','Audit imports','Check row counts.');
INSERT INTO mission_preparations SELECT request_id,'done' FROM plan_turns;
INSERT INTO projects VALUES
    ('00000002-1111-4111-8111-111111111111','API','/historical/api','/historical/api/.git');
INSERT INTO mission_proposals(proposal_id,origin_id,current_revision)
    SELECT '00000003-1111-4111-8111-111111111111',request_id,1 FROM plan_turns;
INSERT INTO mission_revisions
    SELECT proposal_id,1,json_object(
        'proposal_id',proposal_id,'origin_request_id',origin_id,'revision',1,'status','draft',
        'brief',json('{"title":"Audit","objective":"Check imports","constraints":[],
                       "acceptance_criteria":["Keep all rows"],"exploration_ids":[]}'),
        'projects',json_array(json_object(
            'project_id',project_id,'name',name,'base_branch','refs/heads/main',
            'base_commit','aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa')),
        'leader_selection',NULL,'mission_id',NULL
    ),'[]' FROM mission_proposals CROSS JOIN projects;
INSERT INTO mission_approvals(mission_id,proposal_id,revision,conversation_id,brief_json,selection_json)
    SELECT '00000004-1111-4111-8111-111111111111',proposal_id,revision,
           '00000005-1111-4111-8111-111111111111',json_extract(draft_json,'$.brief'),
           '{"configuration":{"agent_id":"mistral-vibe","model":null,"options":{}},"profile_id":null}'
    FROM mission_revisions;
INSERT INTO mission_members
    SELECT mission_id,0,project_id,json_extract(draft_json,'$.projects[0]')
    FROM mission_approvals JOIN mission_revisions USING(proposal_id,revision) CROSS JOIN projects;
INSERT INTO mission_attempts(attempt_id,mission_id,state,reply)
    SELECT '00000006-1111-4111-8111-111111111111',mission_id,'completed','Ready to audit.'
    FROM mission_approvals;
INSERT INTO specify_revisions
    SELECT mission_id,1,'user',NULL,'{"markdown":"Verify row counts","projects":[]}'
    FROM mission_approvals;
INSERT INTO specify_approvals SELECT mission_id,revision FROM specify_revisions;
INSERT INTO mission_delivery_gate
    SELECT mission_id,1,1,'00000007-1111-4111-8111-111111111111' FROM mission_approvals;
INSERT INTO build_authorizations
    SELECT build_id,mission_id,revision,json_object(
        'mission_id',mission_id,'revision',revision,'origin',origin,
        'source_turn_id',NULL,'content',json(content)
    ),'failed','worktree_changed'
    FROM mission_delivery_gate JOIN specify_revisions USING(mission_id);
INSERT INTO build_members
    SELECT build_id,project_id,'refs/heads/main','aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
           'sakti/m/' || mission_id || '/' || project_id,
           json_object('root',root_path,'common',common_dir,'root_id','1:2','common_id','1:3'),
           '1:4','1:5','/historical/build','needs_attention','worktree_changed'
    FROM build_authorizations CROSS JOIN projects;
INSERT INTO slice_generations
    SELECT build_id,'00000008-1111-4111-8111-111111111111','ready',NULL,
           json_object('slices',json_array(json_object(
               'id','api','title','Inspect','objective','Check counts','project_id',project_id,
               'depends_on',json('[]'),'worker',json('{"agent_id":"pi","model":null,"options":{}}')
           )))
    FROM build_members;
INSERT INTO slice_attempts
    SELECT build_id,'api',project_id,'00000009-1111-4111-8111-111111111111',base_commit,
           'sakti/w/' || mission_id || '/00000009-1111-4111-8111-111111111111',
           '/historical/worker','1:6','prepared',NULL
    FROM build_members JOIN build_authorizations USING(build_id);
INSERT INTO lifecycle_state(build_id,phase,round,version)
    SELECT build_id,'build',1,2 FROM build_authorizations;
INSERT INTO lifecycle_worker_attempts
    SELECT attempt_id,build_id,slice_id,project_id,base_commit,branch,path,directory_id,
           'failed',7,'ask_for_approval','protocol_error' FROM slice_attempts;
INSERT INTO lifecycle_current_workers
    SELECT build_id,slice_id,project_id,attempt_id FROM slice_attempts;
INSERT INTO worker_modes SELECT build_id,'ask_for_approval' FROM lifecycle_state;
INSERT INTO worker_control(attempt_id,selection_json,safe)
    SELECT attempt_id,'{"configuration":{"agent_id":"pi","model":null,"options":{}},"profile_id":null}',0
    FROM lifecycle_worker_attempts;
INSERT INTO worker_runs
    SELECT '00000010-1111-4111-8111-111111111111',attempt_id,2,'dispatched',1,2100,NULL,'Inspected.'
    FROM worker_control UNION ALL
    SELECT '00000011-1111-4111-8111-111111111111',attempt_id,4,'dispatched',1,2101,NULL,'No rows dropped.'
    FROM worker_control UNION ALL
    SELECT '00000012-1111-4111-8111-111111111111',attempt_id,6,'dispatched',1,2102,'protocol_error','Partial.'
    FROM worker_control;

-- A claimed decision is historical evidence, not authority to run again.
INSERT INTO worker_action_requests
    SELECT '00000013-1111-4111-8111-111111111111',attempt_id,operation_id,
           lower(hex(zeroblob(32))),lower(hex(zeroblob(32))),'Read counts','ask_for_approval',
           selection_json,path,directory_id,NULL,base_commit,branch,1,2,0,'allow','claimed'
    FROM worker_control JOIN worker_runs USING(attempt_id)
         JOIN slice_attempts USING(attempt_id) WHERE generation=4;
INSERT INTO worker_action_receipts
    SELECT permission_id,attempt_id,operation_id,action_sha256,context_sha256,decision
    FROM worker_action_requests;
INSERT INTO worker_chat_attempts
    SELECT attempt_id,'closed','bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb' FROM worker_control;
INSERT INTO worker_chat_messages
    SELECT 7,attempt_id,'00000014-1111-4111-8111-111111111111','Were rows lost?','replied',operation_id
    FROM worker_runs WHERE generation=4 UNION ALL
    SELECT 8,attempt_id,'00000015-1111-4111-8111-111111111111','Recheck.','failed',operation_id
    FROM worker_runs WHERE generation=6;
COMMIT;
