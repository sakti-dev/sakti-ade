// Managed native Pi 0.99.0. Only inspection tools and the Host grant are active.
import {realpath} from "node:fs/promises";
import {createConnection} from "node:net";
import {isAbsolute, relative, resolve, sep} from "node:path";

const codeOnly = process.env.SAKTI_PI_CODEMODE_ONLY === "1";
delete process.env.SAKTI_PI_CODEMODE_ONLY;
const address = process.env.SAKTI_LIFECYCLE_SOCKET;
const review = process.env.SAKTI_PI_REVIEW_SCHEMA;
const submissionOnly = process.env.SAKTI_PI_SUBMISSION_ONLY === "1";
delete process.env.SAKTI_PI_SUBMISSION_ONLY;
delete process.env.SAKTI_PI_REVIEW_SCHEMA;
delete process.env.SAKTI_LIFECYCLE_SOCKET;
delete process.env.SAKTI_PI_LIFECYCLE_EXTENSION;

// Reconnecting does not reset the Host's call budget or graph observation.
function rpc(method, params) {
    return new Promise((resolve, reject) => {
        const socket = createConnection(address);
        let text = "";
        const failed = () => {
            socket.destroy();
            reject(new Error("Sakti tool unavailable"));
        };
        const send = fields => socket.write(JSON.stringify({jsonrpc:"2.0", ...fields}) + "\n");
        socket.setTimeout(codeOnly && method === "tools/call" ? 630000 : 30000, failed);
        socket.setEncoding("utf8");
        socket.on("error", failed);
        socket.on("connect", () => send({id:1, method:"initialize", params:{
            protocolVersion:"2025-06-18", capabilities:{}, clientInfo:{name:"sakti-pi",version:"1"}
        }}));
        socket.on("data", chunk => {
            text += chunk;
            if (text.length > 1024*1024) return failed();
            if (!text.endsWith("\n")) return;
            try {
                const reply = JSON.parse(text);
                text = "";
                if (reply.error || reply.jsonrpc !== "2.0") return failed();
                if (reply.id === 1 && reply.result.protocolVersion === "2025-06-18") {
                    send({method:"notifications/initialized"});
                    send({id:2,method,params});
                } else if (reply.id === 2) {
                    socket.destroy();
                    resolve(reply.result);
                } else failed();
            } catch { failed(); }
        });
        socket.on("end", failed);
    });
}

export default function install(pi) {
    let ready = false;
    const inspection = !codeOnly && review === undefined && !submissionOnly ? ["read", "grep", "find", "ls"] : [];
    const allowed = new Set();
    const denied = {block:true, reason:"Only this turn's Sakti tools are available"};
    const codeModeDenied = {block:true, reason:"This tool is unavailable. Call sakti_codemode to use the tools available for this turn."};
    pi.on("tool_call", async event => {
        if (codeOnly && (event.toolName !== "sakti_codemode" || event.parentToolCallId != null)) return codeModeDenied;
        if (!ready || !allowed.has(event.toolName) || event.parentToolCallId) return denied;
        if (inspection.includes(event.toolName)) {
            try {
                const cwd = await realpath(process.cwd());
                const target = await realpath(resolve(cwd, event.input.path || "."));
                const offset = relative(cwd, target);
                if (offset === ".." || offset.startsWith(".." + sep) || isAbsolute(offset)) return denied;
            } catch {
                return denied;
            }
        }
    });
    pi.on("session_start", async () => {
        ready = false;
        allowed.clear();
        try {
            if (codeOnly && (review !== undefined || submissionOnly || pi.getActiveTools().length !== 0)) throw new Error();
            pi.setActiveTools([]);
            for (const tool of pi.getAllTools()) {
                if (inspection.includes(tool.name)) allowed.add(tool.name);
            }
            // A Verify session has no discovery route, even via this private
            // socket. Its descriptors come from the managed Host launch.
            const tools = review === undefined
                ? (await rpc("tools/list", {})).tools : JSON.parse(review);
            if (codeOnly && (!Array.isArray(tools) || tools.length !== 1 || tools[0]?.name !== "sakti_codemode")) throw new Error();
            if (review !== undefined && tools[0]?.name !== "read_review_file") throw new Error();
            const hostNames = [];
            for (const tool of tools) {
                if (pi.getAllTools().some(t => t.name === tool.name)) throw new Error();
                allowed.add(tool.name);
                hostNames.push(tool.name);
                pi.registerTool({
                    name: tool.name, label: tool.name, description: tool.description,
                    parameters: tool.inputSchema, exposure: "direct",
                    async execute(_id, args) {
                        if (!ready) throw new Error("Sakti tools not active");
                        if (codeOnly || review !== undefined) {
                            const active = pi.getActiveTools();
                            if (codeOnly && (active.length !== 1 || active[0] !== "sakti_codemode")) throw new Error("Invalid Code Mode grant");
                            if (!active.includes(tool.name) || active.some(name => !allowed.has(name))) throw new Error("Invalid review grant");
                        }
                        const reply = await rpc("tools/call", {name:tool.name, arguments:args});
                        return {content:reply.content, details:reply.structuredContent};
                    }
                });
            }
            const names = Array.from(allowed);
            pi.setActiveTools(names);
            const active = pi.getActiveTools();
            if (active.length !== names.length || active.some(name => !allowed.has(name))) throw new Error();
            if (codeOnly && (active.length !== 1 || active[0] !== "sakti_codemode")) throw new Error();
            await rpc("_sakti/ready", {names:hostNames});
            ready = true;
        } catch {
            pi.setActiveTools([]);
        }
    });
}
