SELECT i.incident_id,i.mission_id,i.project_id
 FROM mission_diff_pending_wakes w
 JOIN mission_diff_incidents i USING(incident_id)
ORDER BY w.sequence LIMIT 100
