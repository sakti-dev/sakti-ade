INSERT INTO mission_preparations
SELECT request_id,'skipped' FROM plan_turns WHERE status='completed';
