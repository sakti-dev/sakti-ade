UPDATE codemode_pending_approvals
SET status = 'interrupted', resolved_ms = MAX(created_ms, :resolved_ms)
WHERE status = 'pending'
