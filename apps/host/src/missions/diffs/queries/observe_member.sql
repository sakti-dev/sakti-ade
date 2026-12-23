SELECT b.build_id,b.revision,b.state AS build_state,m.project_id,
      m.state AS member_state,m.base_branch,m.base_commit,m.branch,
      m.location,m.directory_id,m.path,i.sequence,i.active
 FROM mission_approvals a
 LEFT JOIN mission_delivery_gate g ON g.mission_id=a.mission_id
 LEFT JOIN build_authorizations b
   ON b.mission_id=a.mission_id AND b.build_id=g.build_id
 LEFT JOIN build_members m ON m.build_id=b.build_id AND m.project_id=:project_id
 LEFT JOIN mission_diff_incidents i ON i.sequence=(
     SELECT sequence FROM mission_diff_incidents
      WHERE mission_id=:mission_id AND project_id=:project_id ORDER BY sequence DESC LIMIT 1
 )
WHERE a.mission_id=:mission_id
