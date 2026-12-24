Delegate a bounded read-only task to an explore or general subagent.

Scope explore to the smallest set of relevant Projects. Use provider.list to find exact IDs. Pass both provider and model to select explicitly, or omit both to inherit the parent selection.

Use background: true with the Explore preset and Project scope when you can continue without the result. The receipt contains a worker_id after the Host accepts the launch. Check worker.status or worker.read when the user asks or a completion appears in chat. Use foreground Explore when the result is needed in this turn or the task uses external paths.

{preset:'explore',task:'Trace request handling',projects:['<project_id>']}
