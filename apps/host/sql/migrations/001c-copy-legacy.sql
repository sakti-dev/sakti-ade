INSERT INTO plan_turns(sequence,request_id,status,user_text,assistant_text,error_code)
SELECT sequence,request_id,status,user_text,assistant_text,error_code FROM old_plan_turns;
DROP TABLE old_plan_turns;
