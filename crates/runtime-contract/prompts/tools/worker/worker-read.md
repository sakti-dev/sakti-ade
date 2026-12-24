Read a page of a visible Worker's report.

Pass a worker_id from worker.list or a subagent launch. Include attempt_id when a launch receipt points to a particular attempt. Follow next_cursor to continue reading the same attempt and report revision. On stale_cursor, start a new read with the same worker_id. Use worker.status to check whether the Worker is still active.

return text(await worker.read({worker_id:"<worker_id>"}))
