// Synthetic Pi extension API, real Host extension and process-bound socket.
import assert from "node:assert/strict";
import {createInterface} from "node:readline";
import {pathToFileURL} from "node:url";

const schema = JSON.parse(process.env.SAKTI_PI_REVIEW_SCHEMA)[0];
const {default: install} = await import(pathToFileURL(process.env.SAKTI_PI_LIFECYCLE_EXTENSION));
const hooks = {};
const tools = [];
let active = [];
install({
    on: (name, hook) => { hooks[name] = hook; },
    registerTool: tool => tools.push(tool),
    getAllTools: () => tools,
    setActiveTools: names => { active = names.slice(); },
    getActiveTools: () => active.slice(),
});
await hooks.session_start();
assert.deepEqual(active, ["read_review_file"]);
assert.equal(tools.length, 1);
const [read] = tools;
assert.equal(read.name, active[0]);
assert.equal(read.exposure, "direct");
assert.deepEqual(read.parameters, schema.inputSchema);
assert.equal((await hooks.tool_call({toolName:"bash"})).block, true);
assert.equal((await hooks.tool_call({toolName:read.name, parentToolCallId:"nested"})).block, true);
assert.equal(await hooks.tool_call({toolName:read.name}), undefined);
console.log("ready");
for await (const line of createInterface({input:process.stdin})) {
    const args = JSON.parse(line);
    const result = await read.execute("call", args);
    assert.deepEqual(JSON.parse(result.content[0].text), result.details);
    active.push("bash");
    await assert.rejects(() => read.execute("after-drift", args));
    console.log(JSON.stringify(result));
    break;
}
