SELECT CAST(json_object('role','captain','user',user_text,'assistant',assistant_text,'state',status,'error',error_code) AS TEXT) AS transcript
  FROM plan_turns WHERE request_id=:operation_id
UNION ALL
SELECT json_object('role','leader','user',prompt,'assistant',reply,'state',state,'error',error)
  FROM specify_turns WHERE turn_id=:operation_id
UNION ALL
SELECT json_object('role','leader','assistant',reply,'state',state,'error',error_code)
  FROM mission_attempts WHERE attempt_id=:operation_id
UNION ALL
SELECT json_object('role','worker','attempt_id',w.attempt_id,'user',m.text,'assistant',w.output,
                   'state',m.status,'dispatch',w.dispatch,'reaped',json(iif(w.reaped=1,'true','false')),'error',w.error_code)
  FROM worker_runs w LEFT JOIN worker_chat_messages m ON m.operation_id=w.operation_id
  WHERE w.operation_id=:operation_id
UNION ALL
SELECT json_object('role','verify','user',m.text,'assistant',v.partial_text,
                   'state',v.state,'dispatch',v.dispatch,'error',v.error_code)
  FROM verify_runs v LEFT JOIN verify_chat_attempts a ON a.run_id=v.run_id
  LEFT JOIN verify_chat_messages m ON m.ordinal=a.ordinal WHERE v.run_id=:operation_id
LIMIT 1
