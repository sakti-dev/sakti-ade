UPDATE toolkit_leader_turns SET state='interrupted',error_code='host_interrupted'
WHERE state='running';
