UPDATE assessment_attempts SET state='unknown' WHERE state IN ('reserved','running');
SELECT id,parent,kind,mission,seal,selection,cwd_identity,active FROM assessment_sessions LIMIT 0;
SELECT id,session,previous,state,witness,partial,submission,checkpoint,position,continuity FROM assessment_attempts LIMIT 0;
SELECT parent,attempt,result FROM assessment_advisories LIMIT 0;
