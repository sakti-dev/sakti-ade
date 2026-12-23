SELECT build_id, completed
FROM mission_resumes
WHERE mission_id = :mission_id AND request_id = :request_id
