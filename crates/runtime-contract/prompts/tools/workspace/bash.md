Run a sandboxed command once, or inspect its saved output by ID. A nonzero original exit is data, not a missing log.

To show part of a test or build log, run the whole command and pass the filter in the separate pipe field. For example, use command: "npm run test" with pipe: "grep FAIL". Putting "| grep FAIL" inside command would save only the matching lines. To change the filter later, copy Search again: await bash({ id: "<id>", pipe: "grep PASS" }) with the actual Output ID. A new filter reads the saved bytes without rerunning the command. With id alone no shell starts. Omit cwd and timeout_ms on ID lookups. Check the command exit separately from the pipe exit. To run a command in a subdirectory, pass it in cwd. Omit cwd for the default worktree root, or choose the relevant offered alias when there is no default. Use shell-relative paths in command and pipe. No network or host home; Git writes fail closed.

{command: "npm run test", pipe: "grep FAIL"}
