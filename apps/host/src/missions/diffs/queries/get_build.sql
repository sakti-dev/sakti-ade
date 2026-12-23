SELECT g.build_id FROM mission_approvals a
 LEFT JOIN mission_delivery_gate g USING(mission_id)
WHERE a.mission_id=:mission_id
