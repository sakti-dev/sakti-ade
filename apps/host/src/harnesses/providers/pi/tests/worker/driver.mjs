// A controlled Pi registry, not a subprocess launcher. The RPC peer owns
// the credential-free, fixed test endpoint. Never execute descriptor values.
import assert from "node:assert/strict";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { readFileSync } from "node:fs";

const [home, id, session, cli, endpoint] = process.argv.slice(2);
const { default: install } = await import(pathToFileURL(join(home, "codedb.mjs")));
const builtins = ["read", "bash", "edit", "write"];
const direct = ["context", "explain", "callpath", "list_dir", "status",
    "search", "symbol", "callers", "outline", "read"].map(s => "codedb_" + s);
const names = direct.map(tool => "mcp__codedb__" + tool);
assert.deepEqual(cli.split(","), [...builtins, ...names]);
const offered = JSON.parse(readFileSync(0, "utf8"));
let active = [...builtins], registration, stopped = false;
const handlers = {};
const pi = {
    on(event, cb) { handlers[event] = cb; },
    registerMcpServer(name, config) {
        assert.equal(registration, undefined);
        registration = {name, config};
    },
    unregisterMcpServer(name) { assert.equal(name, "codedb"); stopped = true; },
    getAllTools() {
        return offered.map(t => ({
            name: "mcp__codedb__" + t.name, sourceInfo: {path: "builtin:mcp"},
            namespace: {name: "mcp__codedb"},
            exposure: registration.config.toolExposure[t.name] ?? registration.config.exposure,
        }));
    },
    getActiveTools() { return active; },
    setActiveTools(list) { active = list; },
};
const ctx = {
    cwd: process.cwd(), isProjectTrusted: () => false,
    sessionManager: {getSessionId: () => id, getSessionFile: () => session || undefined},
};
if (session) {
    install(pi);
    handlers.session_start({reason: "startup"}, {
        ...ctx, sessionManager: {getSessionId: () => "bootstrap", getSessionFile: () => undefined},
    });
    handlers.session_shutdown();
    assert.equal(registration, undefined);
}
install(pi);
handlers.session_start({reason: session ? "resume" : "startup"}, ctx);
assert.equal(registration, undefined);
const event = {systemPromptOptions: {appendSystemPrompt: ""}};
await handlers.before_agent_start(event, ctx);
assert.equal(registration.name, "codedb");
const config = registration.config;
assert.equal(config.type, "stdio");
assert.equal(config.command, endpoint);
assert.deepEqual(config.args, [process.cwd(), "opaque $HOME ; literal"]);
assert.deepEqual(config.env, {});
assert.equal(config.cwd, process.cwd());
assert.equal(config.exposure, "hidden");
assert.deepEqual(config.toolExposure, Object.fromEntries(direct.map(t => [t, "direct"])));
const present = direct.filter(name => offered.some(tool => tool.name === name));
const down = !direct.slice(0, 5).every(name => present.includes(name));
assert.equal(stopped, down);
assert.deepEqual(active, down ? builtins : [...builtins, ...present.map(t => "mcp__codedb__" + t)]);
assert.equal(event.systemPromptOptions.appendSystemPrompt.includes("mcp__codedb__codedb_context"), !down);
handlers.session_shutdown();
console.log(JSON.stringify(active));
