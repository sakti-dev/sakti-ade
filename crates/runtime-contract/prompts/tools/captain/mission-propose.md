Stage a Mission proposal for human review.

Supply exact Project IDs and full refs/heads/ branches. Use `brief.exploration_ids` only for an Exploration ID recorded by the Host for this Captain turn. If there is none, pass `exploration_ids: []`. Explore subagents return a `worker_id` and may also return a `child_run_id` or `attempt_id`. Use `worker.read` when needed and summarize the relevant findings in the brief. Leave those IDs out of `exploration_ids`. If the Host rejects the proposal, correct the indicated field and retry the agreed proposal. A successful receipt means the proposal is staged and awaiting approval.

{brief:{title:'...',objective:'...',constraints:[],acceptance_criteria:['...'],exploration_ids:[]},projects:[{project_id:'<uuid>',base_branch:'refs/heads/main'}]}
