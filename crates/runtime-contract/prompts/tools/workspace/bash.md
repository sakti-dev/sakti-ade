Run a sandboxed command once, or inspect its saved output by ID. A nonzero original exit is data, not a missing log.

Use pipe when you only want to filter what you see. Sakti saves the command's output before running the filter. Putting "| grep FAIL" inside command saves only the matching lines, so a later search can't recover the other lines. Keep pipelines that are part of the operation inside command. To change the filter later, copy the receipt's Search again: await bash(...) example with the actual Output ID and your new pipe. An ID lookup reads the saved output without rerunning the command. With id alone no shell starts. Omit cwd and timeout_ms on ID lookups. Check the command exit separately from the pipe exit. To run in a subdirectory, pass it in cwd. Omit cwd for the default worktree root, or choose the relevant offered alias when there is no default. Use shell-relative paths in command and pipe. No network or host home; Git writes fail closed.

return text(await bash({ command: "npm run test", pipe: "grep FAIL" }));
return text(await bash({ id: "<Output ID from the earlier receipt>", pipe: "grep -C 3 FAIL" }));
