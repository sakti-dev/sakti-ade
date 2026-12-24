List Workers visible in the current conversation and Mission scope.

Use this when the user asks which Workers are active or when you need a worker_id. In Captain, the current Project selection must include all Projects in a Mission to see that Mission's Workers. Follow next_cursor when present. Use worker.status for exact progress, approvals, or blockers.

return text(await worker.list({}))
