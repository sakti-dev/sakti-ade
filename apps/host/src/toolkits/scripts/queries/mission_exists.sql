SELECT EXISTS(SELECT 1 FROM mission_approvals WHERE mission_id = :mission_id) AS present
