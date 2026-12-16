// Pi 0.99.0: only the Host's --extension and builtin:mcp are explicitly loaded.
// Pi constructs a new extension runtime on switch_session. Do not connect the
// bootstrap session or send MCP diagnostics while the Host awaits durable acks.
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";

export default function install(pi) {
    const home = process.env.HOME;
    let profile;
    try {
        profile = JSON.parse(readFileSync(join(home, "codedb.json"), "utf8"));
    } catch {
        return;
    }
    const { name, command, args, cwd, session, base, core, optional } = profile;
    const namespace = "mcp__" + name;
    const modelName = tool => namespace + "__" + tool;
    const canonical = [...core, ...optional];
    const allowed = canonical.map(modelName);
    const bound = ctx => ctx.cwd === cwd && process.cwd() === cwd && !ctx.isProjectTrusted() &&
        (ctx.sessionManager.getSessionFile() ?? null) === session;
    let armed;
    pi.on("session_start", (event, ctx) => {
        armed = undefined;
        if (bound(ctx) && event.reason === (session ? "resume" : "startup")) {
            armed = ctx.sessionManager.getSessionId();
        }
    });
    // builtin:mcp owns connection close on session_shutdown (including switch).
    pi.on("session_shutdown", () => { armed = undefined; });

    pi.on("before_agent_start", async (event, ctx) => {
        const id = armed;
        armed = undefined; // one Host-authorized prompt per process
        if (!id || !bound(ctx) || id !== ctx.sessionManager.getSessionId()) return;
        let registered = false;
        try {
            pi.registerMcpServer(name, {
                type: "stdio", command, args, cwd, env: {}, timeout: 15,
                exposure: "hidden",
                toolExposure: Object.fromEntries(canonical.map(tool => [tool, "direct"])),
            });
            registered = true;
            // Late registration connects asynchronously, without a ready promise.
            // Wait for the connector's declarations, never for the index to warm.
            for (let n = 0; n < 100; n++) {
                const direct = pi.getAllTools().filter(tool =>
                    tool.exposure === "direct" && tool.sourceInfo?.path === "builtin:mcp" &&
                    tool.namespace?.name === namespace && allowed.includes(tool.name)
                ).map(tool => tool.name);
                if (!core.every(tool => direct.includes(modelName(tool)))) {
                    await delay(25);
                    continue;
                }
                const selected = [...base, ...direct];
                pi.setActiveTools(selected);
                const active = pi.getActiveTools().slice().sort();
                if (!bound(ctx) || id !== ctx.sessionManager.getSessionId() ||
                    JSON.stringify(active) !== JSON.stringify(selected.slice().sort())) break;
                writeFileSync(join(home, "codedb-active"), JSON.stringify({ session: id, tools: active }),
                    { flag: "wx", mode: 0o600 });
                event.systemPromptOptions.appendSystemPrompt +=
                    "\nPrefer " + modelName("codedb_context") + " for navigation and " +
                    modelName("codedb_explain") + " for definitions/callers in this worktree. " +
                    "For cold, stale, unavailable or incomplete results use read and scoped literal " +
                    "search via bash. Keep using edit, write and bash for changes and tests.";
                return;
            }
        } catch {
            // No arbitrary diagnostics on the JSONL RPC channel.
        }
        if (registered) pi.unregisterMcpServer(name);
        pi.setActiveTools(base);
    });
}
