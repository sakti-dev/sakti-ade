Check the current attempt, progress, and outcome of one visible Worker.

Pass a worker_id from worker.list or a background subagent launch. Distinguish a completed Worker from an integrated Work Slice. Use the observed status and blocker when answering the user. For the Mission dependency graph, use orchestration.status when available.

return text(await worker.status({worker_id:"<worker_id>"}))
