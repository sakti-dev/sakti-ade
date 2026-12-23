-- Neither a missing reply nor a checkpoint from an earlier turn proves that
-- the interrupted prompt was never accepted. Preserve its partial transcript.
UPDATE project_onboarding SET document=json_set(document,'$.state','failed',
    '$.restart_interrupted',json('true'),'$.notice',
    'Host restarted during this turn. Send a new message to continue with the saved draft.')
WHERE json_extract(document,'$.state')='running';
