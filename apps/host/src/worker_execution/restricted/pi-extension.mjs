// Managed Pi 0.99.0 only. No optional packages or user-selected extensions.
// Verify core provenance with getAllTools, not a provider-reported tool label.
// https://docs.pi.dev/latest/extensions#tool-events
import { createHash, randomUUID } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { createConnection } from "node:net";
import { basename, dirname, join } from "node:path";

const native = process.env.SAKTI_PI_NATIVE === "1";
delete process.env.SAKTI_PI_NATIVE;
const socket = process.env.SAKTI_PI_SOCKET;
const secret = process.env.SAKTI_PI_SECRET;
delete process.env.SAKTI_PI_SOCKET;
delete process.env.SAKTI_PI_SECRET;
const root = dirname(socket);
const cwd = process.cwd();
const operation = basename(root);
const context = readFileSync(join(root, "context"), "utf8");
if (!/^[a-f0-9]{64}$/.test(secret) || !/^[a-f0-9]{64}$/.test(context)) {
    throw new Error("Invalid Worker policy");
}

// Identical to serde_json's sorted UTF-8 object keys, including numeric keys.
// Reject lossy values rather than signing a different action.
function canonical(value, depth = 0) {
    if (depth > 24) throw new Error("Invalid action");
    if (value === null || typeof value === "boolean" || typeof value === "string" ||
        Number.isSafeInteger(value)) return JSON.stringify(value);
    if (Array.isArray(value)) {
        return "[" + value.map(v => canonical(v, depth + 1)).join(",") + "]";
    }
    if (typeof value !== "object" || ![Object.prototype, null].includes(Object.getPrototypeOf(value))) {
        throw new Error("Invalid action");
    }
    const keys = Object.keys(value).sort((a, b) => Buffer.compare(Buffer.from(a), Buffer.from(b)));
    return "{" + keys.map(k => JSON.stringify(k) + ":" + canonical(value[k], depth + 1)).join(",") + "}";
}

function identify(pi, event) {
    const name = event.toolName;
    const tools = pi.getAllTools().filter(tool => tool.name === name);
    const core = tools.length === 1 && tools[0].sourceInfo?.source === "builtin" &&
        tools[0].sourceInfo.path === "builtin:" + name && !tools[0].namespace &&
        !tools[0].reachesTools && !event.parentToolCallId;
    return (core ? "builtin:" : "external:") + name;
}

function ask(line, id) {
    return new Promise(resolve => {
        const client = createConnection(socket);
        const finish = allowed => {
            client.destroy();
            resolve(allowed);
        };
        let data = "";
        client.setTimeout(180_000, () => finish(false));
        client.on("connect", () => client.write(line));
        client.on("data", block => {
            data += block.toString("utf8");
            if (data.length > 512) finish(false);
        });
        client.on("end", () => {
            try {
                const reply = JSON.parse(data);
                finish(reply.version === 1 && reply.decision === "allow" &&
                    reply.permission_id === id && Object.keys(reply).length === 3 &&
                    JSON.stringify(reply) + "\n" === data);
            } catch {
                finish(false);
            }
        });
        client.on("error", () => finish(false));
        client.on("close", () => resolve(false));
    });
}

export default function install(pi) {
    const block = {block: true, reason: "Worker policy did not authorize this action"};
    let active, bound;
    // Native restricted sessions start in memory. Only a successful
    // switch may arm this operation's freshly installed action hook.
    const binding = ctx => {
        const id = ctx.sessionManager.getSessionId();
        const file = ctx.sessionManager.getSessionFile();
        if (!id || !file || ctx.cwd !== cwd || process.cwd() !== cwd) return;
        return createHash("sha256").update([operation, context, id, file].join("\0")).digest("hex");
    };
    if (native) {
        pi.on("session_start", (event, ctx) => {
            bound = undefined;
            if (event.reason !== "resume" || active) return;
            const proof = binding(ctx);
            if (!proof) return;
            writeFileSync(join(root, "switched"), proof, {mode: 0o600, flag: "wx"});
            bound = proof;
        });
        pi.on("session_shutdown", () => { bound = undefined; });
    }
    pi.on("tool_result", event => {
        if (active === event.toolCallId) active = undefined;
    });
    pi.on("tool_call", async (event, ctx) => {
        // Pi can preflight siblings before execution. Do not overlap an
        // approved command with an automatically checked path.
        if (native && (!bound || binding(ctx) !== bound)) return block;
        if (active || !event.toolCallId || ctx.cwd !== cwd || process.cwd() !== cwd) return block;
        active = event.toolCallId;
        let allowed = false;
        try {
            const tool = identify(pi, event);
            const args = event.input;
            const action = canonical([tool, args]);
            const id = randomUUID();
            const request = {
                version: 1, secret, permission_id: id, tool, args,
                action_sha256: createHash("sha256").update(action).digest("hex"),
                context_sha256: context,
            };
            const line = canonical(request) + "\n";
            if (Buffer.byteLength(line) > 65536 || !await ask(line, id)) return block;
            if (native && (!bound || binding(ctx) !== bound)) return block;
            if (active !== event.toolCallId || process.cwd() !== cwd || ctx.cwd !== cwd ||
                canonical([identify(pi, event), event.input]) !== action) return block;
            allowed = true;
            return undefined;
        } catch {
            return block;
        } finally {
            if (!allowed) active = undefined;
        }
    });
    writeFileSync(join(root, "ready"), operation, {mode: 0o600, flag: "wx"});
}
