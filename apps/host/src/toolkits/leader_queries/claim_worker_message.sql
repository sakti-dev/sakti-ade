UPDATE toolkit_leader_turns SET state='running' WHERE turn_id=:turn_id AND state='queued'
