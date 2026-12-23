UPDATE mission_resumes SET completed = 1
WHERE mission_id = :mission_id AND request_id = :request_id
