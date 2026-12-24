Stage the orchestration plan for the exact saved specification revision. Supply modes.seq, modes.dag, and modes.max so the user can choose one.

Use agent configurations {agent_id, model, options} with exact IDs from provider.list. Every mode has steps. Sequential also has one builder configuration. Sequential steps are ordered {id, kind:"todo", title} items followed by Verify. In the parallel modes, each Work Slice has {id, kind:"work_slice", title, project_id, depends_on, agent}. Max Parallel also has Contract Freeze steps with {id, kind:"contract_freeze", title, project_id, depends_on:[], agent, summary}. Make Workers wait for the required freeze and for any real implementation dependencies. Each mode ends with one {id, kind:"verify", title, depends_on, agent} step after all Build work.

Keep the preview compact. Write detailed handoffs only for the mode the user ultimately approves.
