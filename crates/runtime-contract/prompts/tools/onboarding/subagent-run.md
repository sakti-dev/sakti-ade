Delegate read-only repository exploration.

Only explore is granted. Use provider.list to find exact IDs. Pass both provider and model to select explicitly, or omit both to inherit the parent selection.

return text(await subagent.run({preset:'explore',task:'Identify documented test commands'}))
