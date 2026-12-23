// This factory and its private callbacks are never reachable through globalThis.
((names, native) => {
    "use strict";
    const { call, emit, get, put, stop, close, isProxy } = native;
    const origins = new WeakMap();
    const pending = new Map();
    const { stringify, parse } = JSON;
    const has = Object.hasOwn;
    const locked = (object, key, value) =>
        Object.defineProperty(object, key, { value, configurable: false, writable: false });
    const expose = (key, value) => locked(globalThis, key, Object.freeze(value));
    const err = (message, code) => Object.assign(new Error(message), { code });
    const format = (value, log) => {
        if (log && value instanceof Error) return String(value.stack || value.message);
        if (typeof value === "object" && value !== null) {
            try { return stringify(value) ?? "[unserializable]"; }
            catch { return "[unserializable]"; }
        }
        return String(value);
    };
    // Bounded-distance band; a very long unrelated name costs O(name length), not a matrix.
    function near(x, y) {
        if (x.includes(y) || y.includes(x)) return true;
        if (Math.abs(x.length - y.length) > 3) return false;
        let prev = new Map([[0, 0], [1, 1], [2, 2], [3, 3]]);
        for (let i = 1; i <= x.length; i++) {
            const row = new Map();
            if (i <= 3) row.set(0, i);
            for (let j = Math.max(1, i - 3); j <= Math.min(y.length, i + 3); j++) {
                const d = Math.min((prev.get(j) ?? 4) + 1, (row.get(j - 1) ?? 4) + 1,
                    (prev.get(j - 1) ?? 4) + Number(x[i - 1] !== y[j - 1]));
                if (d <= 3) row.set(j, d);
            }
            if (!row.size) return false;
            prev = row;
        }
        return prev.has(y.length);
    }

    function issue(kind, name, args) {
        return new Promise((resolve, reject) => {
            const encoded = stringify(args);
            if (typeof encoded !== "string") throw new TypeError("Expected JSON arguments");
            if (encoded.length > 8 * 1024 * 1024) throw new RangeError("Tool arguments exceed IPC frame limit");
            // Only the serialized arguments being sent determine presentation.
            // Never reread guest getters, keep their arguments alive, or mark the raw receipt.
            const arg = kind === "tool" && (name === "bash" || name === "ls")
                ? parse(encoded) : null;
            const origin = kind === "tool" ? {
                name, initial: name === "bash" && typeof field(arg, "command") === "string"
                    && !has(arg, "id"),
                path: name === "ls" ? stringField(arg, "path") : undefined,
            } : null;
            const result = call(kind, name, encoded);
            // A successful admission returns a tagged decimal ID; all other results are local rejections.
            if (result[0] !== "#") throw err(result, "call_limit");
            pending.set(Number(result.slice(1)), { resolve, reject, origin });
        });
    }
    const table = Object.create(null);
    const groups = Object.create(null);
    const reserved = new Set([
        "api", "text", "console", "store", "load", "exit", "globalThis",
        "then", "constructor", "prototype", "__proto__",
        "SharedArrayBuffer", "Atomics", "setTimeout", "setInterval",
        "clearTimeout", "clearInterval", "fetch", "require", "print", "os", "std", "bjson",
        "scriptArgs", "process", "eval", "Function", "consoleLog",
        "Object", "Array", "Promise", "String", "Number", "Boolean", "Error",
        "TypeError", "RangeError", "ReferenceError", "SyntaxError", "EvalError", "URIError",
        "AggregateError", "Map", "Set", "WeakMap", "WeakSet", "RegExp", "JSON", "Math",
        "Reflect", "Proxy", "Symbol", "BigInt", "Date", "ArrayBuffer", "DataView", "Int8Array",
        "Uint8Array", "Uint8ClampedArray", "Int16Array", "Uint16Array", "Int32Array",
        "Uint32Array", "Float32Array", "Float64Array", "BigInt64Array", "BigUint64Array",
    ]);
    for (const name of names) {
        if (typeof name !== "string" || !name.length || name === "then") continue;
        const dot = name.indexOf(".");
        if (dot === -1) {
            if (reserved.has(name) || has(table, name)) continue;
            const fn = Object.freeze((args = {}) => issue("tool", name, args ?? {}));
            locked(table, name, fn);
        } else {
            const group = name.slice(0, dot);
            const member = name.slice(dot + 1);
            if (!group || !member || member.includes(".") || reserved.has(group)
                || member === "then" || member === "constructor" || member === "prototype"
                || member === "__proto__") continue;
            if (!has(groups, group)) groups[group] = Object.create(null);
            if (has(groups[group], member)) continue;
            Object.defineProperty(groups[group], member, {
                value: Object.freeze((args = {}) => issue("tool", name, args ?? {})),
                configurable: false,
                writable: false,
                enumerable: true,
            });
        }
    }
    for (const bare of Object.getOwnPropertyNames(table)) {
        if (!has(groups, bare)) expose(bare, table[bare]);
    }
    for (const group of Object.getOwnPropertyNames(groups)) {
        const members = groups[group];
        const memberNames = Object.keys(members);
        Object.freeze(members);
        expose(group, new Proxy(members, {
            get(target, key) {
                if (key === "then" || typeof key === "symbol") return undefined;
                if (has(target, key)) return target[key];
                const suggestions = memberNames
                    .filter(m => near(String(key), m))
                    .slice(0, 3)
                    .map(m => group + "." + m);
                const hint = suggestions.length ? " Did you mean: " + suggestions.join(", ") + "?" : "";
                throw new Error('Unknown tool "' + group + "." + String(key) + '".' + hint + ' Call api("' + group + '") to inspect available tools.');
            },
        }));
    }
    expose("api", (...args) => issue("discovery", "", args));

    const send = (level, value) => {
        if (!emit(level, value)) throw err("Output limit exceeded", "output_limit");
    };
    // Tool objects remain mutable raw JSON. Reflection during text() is data-only:
    // no toJSON, getters, proxy traps, iterator hooks, or implicit object-to-string calls.
    const ACCESSOR = Symbol("accessor");
    function field(object, key) {
        if (!object || typeof object !== "object" || isProxy(object)) return undefined;
        const d = Object.getOwnPropertyDescriptor(object, key);
        return d === undefined ? undefined : has(d, "value") ? d.value : ACCESSOR;
    }
    const stringField = (o, k) => {
        const v = field(o, k);
        return typeof v === "string" ? v : undefined;
    };
    const array = o => o !== null && typeof o === "object" && !isProxy(o) && Array.isArray(o);
    const CUT = "\n[… display clipped …]";
    const actions = new Set(["assessment", "build", "mission", "onboarding", "orchestration",
        "project", "script", "specify", "subagent", "verify", "work_slice", "worker"]);
    const outcomes = [
        ["pending_confirmation", "Awaiting confirmation"], ["ready", "Ready for review"],
        ["submitted", "Submitted"], ["recorded", "Recorded"], ["updated", "Updated"],
        ["queued", "Queued"], ["staged", "Staged"], ["taken_over", "Taken over by Leader"],
        ["accepted", "Accepted"],
    ];
    function render(values) {
        // A standalone string is already rendered. No JS copy; the existing byte,
        // escaped-frame and aggregate limits still apply at the native emit boundary.
        if (values.length === 1 && typeof values[0] === "string") return values[0];
        const chunks = [];
        const ancestors = new WeakSet();
        let remaining = 128 * 1024 - 64, entries = 512, omitted = false, defined = false;
        function prefix(s, cap, completeLines = false) {
            const room = Math.min(remaining, cap);
            let i = 0, bytes = 0, lastLine = 0, lineBytes = 0, unpaired = false;
            while (i < s.length && bytes < room) {
                const c = s.codePointAt(i);
                const n = c < 128 ? 1 : c < 2048 ? 2 : c <= 65535 ? 3 : 4;
                if (bytes + n > room) break;
                if (c === 10) { lastLine = i; lineBytes = bytes; }
                if (c >= 0xd800 && c <= 0xdfff) unpaired = true;
                bytes += n;
                i += n === 4 ? 2 : 1;
            }
            if (completeLines && i < s.length && s.charCodeAt(i) !== 10) {
                i = lastLine; bytes = lineBytes;
            }
            if (i) {
                const piece = i === s.length ? s : s.slice(0, i);
                chunks.push(unpaired ? piece.replace(/[\ud800-\udfff]/gu, "\ufffd") : piece);
            }
            remaining -= bytes;
            return i;
        }
        function write(s, cap = remaining) { return prefix(s, cap) === s.length; }
        function add(s, cap) { if (!write(s, cap)) omitted = true; }
        function take() {
            if (entries <= 0 || remaining <= 0) { omitted = true; return false; }
            entries--;
            return true;
        }
        function generic(v, depth) {
            if (v === null) { add("null"); return; }
            if (v === ACCESSOR) { add("[accessor]"); return; }
            switch (typeof v) {
                case "string": add(v); return;
                case "number": case "boolean": case "undefined": add(String(v)); return;
                case "object": break;
                default: add("[" + typeof v + "]"); return;
            }
            if (isProxy(v)) { add("[proxy]"); return; }
            const list = Array.isArray(v);
            if (!list && Object.getPrototypeOf(v) !== Object.prototype && Object.getPrototypeOf(v) !== null) {
                add("[unsupported object]"); return;
            }
            if (ancestors.has(v)) { add("[cycle]"); return; }
            if (depth >= 8) { add("[depth limit]"); return; }
            ancestors.add(v);
            const indent = "  ".repeat(depth);
            let count = 0;
            function entry(key, value) {
                if (count++ || depth) add("\n");
                add(indent);
                if (list) add("- ");
                else { add(key, 256); add(": "); }
                generic(value, depth + 1);
            }
            if (list) {
                const n = field(v, "length");
                for (let i = 0; i < n && take(); i++) entry("", field(v, i));
            } else {
                // Normal record with frozen Object.prototype (or null): no inherited
                // enumerable fields. No recursive snapshots or giant stringification.
                for (const k in v) {
                    if (!take()) break;
                    entry(k, field(v, k));
                }
            }
            if (!count) add(list ? "[]" : "{}");
            ancestors.delete(v);
        }
        function context(lines, separator) {
            if (!array(lines)) return;
            const n = field(lines, "length");
            for (let i = 0; i < n && take(); i++) {
                const line = field(lines, i);
                if (typeof line === "string") {
                    if (separator) add("\n");
                    add("  "); add(line);
                    if (!separator) add("\n");
                }
            }
        }
        function rows(items, empty, draw) {
            const n = field(items, "length");
            if (!n) { add(empty); return; }
            for (let i = 0; i < n && take(); i++) {
                if (i) add("\n");
                const row = field(items, i);
                if (!draw(row)) generic(row, 0);
            }
        }
        function heading(name, title) {
            add(name, 256);
            if (title) { add(" · "); add(title, 2048); }
            add("\n");
        }
        function bash(v, origin) {
            const id = origin.id;
            const code = field(v, "exit_code"), pipe = field(v, "pipe_exit_code");
            function status(label, n, state) {
                add(label);
                if (Number.isSafeInteger(n)) add(String(n));
                else add("unavailable");
                if (state && (state !== "completed" || !Number.isSafeInteger(n))) {
                    add(" ("); add(state, 128); add(")");
                }
            }
            heading("bash", stringField(v, "command"));
            status("Command exit: ", code, stringField(v, "command_status"));
            if (pipe !== undefined || stringField(v, "pipe_status") !== undefined) {
                add(" · "); status("Pipe exit: ", pipe, stringField(v, "pipe_status"));
            }
            if (id) { add("\nOutput ID: "); add(id); }
            // Old receipts used overflow_id, not a reusable Bash ID.
            const legacy = !id && stringField(v, "overflow_id");
            if (legacy) { add("\nOverflow artifact: "); add(legacy, 256); }
            const hint = origin.initial && id
                ? "\n\nSearch again: await bash({ id: " + stringify(id) + ', pipe: "grep FAIL" })' : "";
            const clipped = field(v, "truncated") === true;
            add("\n\n");
            // Reserve enough for both clipping notices and the exact initial-only hint.
            if (!write(stringField(v, "output") ?? "", Math.max(0, remaining - hint.length * 4 - 160)))
                add(CUT);
            if (clipped) add("\n[… saved log or displayed excerpt truncated …]");
            add(hint);
        }
        function tool(v, origin) {
            const name = origin.name, path = stringField(v, "path");
            const clipped = () => {
                if (field(v, "truncated") === true) add("\n[… results truncated …]");
            };
            if (name === "onboarding.ready") {
                const status = stringField(v, "status");
                const reason = stringField(v, "reason");
                if (status === "staged" || field(v, "ready") === true) {
                    heading(name, "Review staged");
                    add("The Host publishes Changes and Complete after this turn settles and the draft still matches. Stop editing and end the turn.");
                } else if (status === "already_staged") {
                    heading(name, "Review already staged");
                    add(reason ?? "This call did not replace the earlier review.");
                } else if (status === "validated") {
                    heading(name, "Validation passed");
                    add(reason ?? "No review was staged.");
                } else {
                    heading(name, "Review rejected");
                    add("This call did not stage a review.");
                    if (reason !== undefined) { add("\n"); add(reason); }
                }
                const files = field(v, "changed_files");
                if (array(files) && field(files, "length")) {
                    add("\nChanged files\n");
                    rows(files, "", file => {
                        if (typeof file !== "string") return false;
                        add(file);
                        return true;
                    });
                }
                return;
            }
            if (name === "bash" && typeof field(v, "output") === "string") {
                bash(v, origin); return;
            }
            if (name === "read") {
                const anchors = stringField(v, "anchored_content");
                const body = anchors ?? stringField(v, "content");
                if (body !== undefined || field(v, "binary") === true) {
                    heading(name, path);
                    let shown = 0;
                    if (body !== undefined) {
                        shown = prefix(body, Math.max(0, remaining - 240), anchors !== undefined);
                        if (shown !== body.length) add(CUT);
                    } else {
                        add("Binary file");
                        const bytes = field(v, "bytes"), mime = stringField(v, "mime_hint");
                        if (Number.isSafeInteger(bytes)) add(" · " + bytes + " bytes");
                        if (mime) { add(" · "); add(mime, 128); }
                    }
                    if (field(v, "truncated") === true || (body !== undefined && shown !== body.length)) {
                        const end = field(v, "end_line"), total = field(v, "total_lines");
                        add("\n[… page truncated");
                        if (Number.isSafeInteger(end) && Number.isSafeInteger(total)) {
                            add("; through line " + end + " of " + total);
                            // Host omits partial byte-capped lines from anchored_content.
                            // Use the last actual numbered row, not a guessed anchor.
                            let next = end + 1;
                            if (anchors !== undefined) {
                                const pos = shown > 0 ? anchors.lastIndexOf("\n", shown - 1) : -1;
                                const row = pos < 0 ? null : /^(\d{1,10}):/.exec(anchors.slice(pos + 1, Math.min(shown, pos + 14)));
                                const start = field(v, "start_line");
                                if (row) next = Number(row[1]) + 1;
                                else if (Number.isSafeInteger(start)) next = start;
                            } else if (body !== undefined && shown < body.length && Number.isSafeInteger(field(v, "start_line"))) {
                                next = field(v, "start_line");
                                for (let i = 0; i < shown; i++) if (body.charCodeAt(i) === 10) next++;
                            }
                            if (next >= 1 && next <= total) add("; next offset: " + next);
                        }
                        add(" …]");
                    }
                    return;
                }
            }
            if (name === "provider.list" && array(field(v, "providers"))) {
                heading(name);
                rows(field(v, "providers"), "No selectable providers", provider => {
                    const id = stringField(provider, "id");
                    const models = field(provider, "models");
                    if (id === undefined || !array(models)) return false;
                    add(id);
                    add("\n");
                    rows(models, "No explicit models on this page", model => {
                        const modelId = stringField(model, "id");
                        if (modelId === undefined) return false;
                        add("  " + modelId);
                        return true;
                    });
                    return true;
                });
                const next = field(v, "next_offset");
                if (Number.isSafeInteger(next)) add("\nNext offset: " + next);
                return;
            }
            const key = name === "ls" ? "entries" : name === "find" ? "files" :
                name === "grep" ? "matches" : (name === "skill.read" || name === "skill.list") ? "skills" : "";
            const items = key && field(v, key);
            if (key && array(items)) {
                heading(name, origin.path);
                rows(items, name === "ls" ? "Empty directory" : name === "find" ? "No matching files" :
                    name === "grep" ? "No matches" : "No skills", row => {
                    if (name === "find" && typeof row === "string") { add(row); return true; }
                    if (name === "grep") {
                        const file = stringField(row, "path"), line = field(row, "line"), match = stringField(row, "text");
                        if (file === undefined || !Number.isSafeInteger(line) || match === undefined) return false;
                        context(field(row, "before"), false);
                        add(file); add(":" + line + ": "); add(match);
                        context(field(row, "after"), true);
                        return true;
                    }
                    const file = stringField(row, "name");
                    if (file === undefined) return false;
                    add(file);
                    if (name === "ls" && field(row, "kind") === "dir") add("/");
                    const desc = name !== "ls" && stringField(row, "description");
                    if (desc) { add(" · "); add(desc); }
                    return true;
                });
                const next = field(v, "next_offset");
                if (Number.isSafeInteger(next)) add("\nNext offset: " + next);
                clipped(); return;
            }
            if (name === "apply_patch" && !stringField(v, "diff")) {
                const kinds = ["added", "modified", "deleted"];
                let lines = false;
                for (let i = 0; i < kinds.length; i++) {
                    const paths = field(v, kinds[i]);
                    if (!array(paths) || !field(paths, "length")) continue;
                    if (!lines) heading(name); else add("\n");
                    lines = true;
                    rows(paths, "", item => {
                        if (typeof item !== "string") return false;
                        add(kinds[i] + ": "); add(item); return true;
                    });
                }
                if (lines) { clipped(); return; }
            }
            let body;
            if (name === "apply_patch" || name === "edit" || name === "hashline_edit" || name === "verify.diff")
                body = stringField(v, "diff");
            else if (name === "web_fetch" || name === "skill.read") body = stringField(v, "content");
            else if (name.startsWith("codedb.")) body = stringField(v, "text") ?? stringField(v, "content") ?? stringField(v, "hint");
            else if (name === "write" && typeof field(v, "created") === "boolean")
                body = field(v, "created") ? "File added" : "File updated";
            else if (actions.has(name.split(".", 1)[0])) {
                body = stringField(v, "error") ?? stringField(v, "reason") ?? stringField(v, "message")
                    ?? stringField(v, "summary") ?? stringField(v, "status");
                for (let i = 0; body === undefined && i < outcomes.length; i++)
                    if (field(v, outcomes[i][0]) === true) body = outcomes[i][1];
            }
            if (body !== undefined) {
                heading(name, path ?? (name === "web_fetch" ? stringField(v, "final_url") : undefined));
                add(body);
                if (name === "hashline_edit") {
                    const excerpt = stringField(v, "updated_excerpt"), warnings = field(v, "warnings");
                    if (excerpt) { add("\nUpdated excerpt:\n"); add(excerpt); }
                    if (array(warnings) && field(warnings, "length")) {
                        add("\nWarnings:\n"); generic(warnings, 0);
                    }
                } else if (actions.has(name.split(".", 1)[0])) {
                    // Keep opaque handles needed for a later status/decision call.
                    const ids = ["id", "subagent_id", "child_run_id", "run_id", "review_id", "work_slice_id",
                        "mission_id", "project_id", "proposal_id", "request_id"];
                    for (let i = 0; i < ids.length; i++) {
                        const id = stringField(v, ids[i]);
                        if (id) { add("\n" + ids[i] + ": "); add(id, 256); }
                    }
                    if (name === "subagent.run") {
                        const provider = stringField(v, "provider"), model = stringField(v, "model");
                        if (provider) { add("\nProvider: "); add(provider, 64); }
                        if (model) { add("\nModel: "); add(model, 256); }
                    }
                }
                clipped(); return;
            }
            generic(v, 0);
        }
        for (let i = 0; i < values.length; i++) {
            const v = values[i];
            if (v === undefined) continue;
            if (!take()) break;
            if (defined) add("\n\n");
            defined = true;
            const origin = v !== null && typeof v === "object" && origins.get(v);
            if (origin) tool(v, origin); else generic(v, 0);
        }
        if (!defined) return undefined;
        if (omitted) chunks.push(CUT);
        return chunks.join("");
    }
    expose("text", (...values) => {
        const rendered = render(values);
        if (rendered !== undefined) send("", rendered);
    });
    const logger = Object.create(null);
    for (const level of ["log", "info", "warn", "error", "debug"]) {
        locked(logger, level, Object.freeze((...args) => send(level, args.map(v => format(v, true)).join(" "))));
    }
    expose("console", logger);
    expose("store", (key, value) => {
        if (typeof key !== "string" || !key.length) throw new TypeError("Expected non-empty store key");
        const data = value === undefined ? null : stringify(value);
        if (data === undefined) throw new TypeError("Expected a JSON value");
        const message = put(key, data);
        if (message) throw new RangeError(message);
    });
    expose("load", key => {
        if (typeof key !== "string" || !key.length) throw new TypeError("Expected non-empty store key");
        const data = get(key);
        return data == null ? undefined : parse(data);
    });
    expose("exit", value => {
        if (!close()) throw new Error("Script already settled");
        if (value !== undefined) send("return", format(value, false));
        stop();
        throw new Error("Script exited");
    });

    // Bind global variables themselves, not only prototypes: callbacks continue
    // using these names after guest code has run. Expose no native transport.
    const constructors = [Function, (async () => {}).constructor, (function* () {}).constructor,
        (async function* () {}).constructor];
    for (const ctor of constructors) {
        locked(ctor.prototype, "constructor", undefined);
        Object.freeze(ctor.prototype);
        Object.freeze(ctor);
    }
    for (const key of ["SharedArrayBuffer", "Atomics", "setTimeout", "setInterval",
        "clearTimeout", "clearInterval", "fetch", "require", "print", "os", "std", "bjson",
        "scriptArgs", "process", "eval", "Function", "consoleLog"]) {
        if (!Reflect.deleteProperty(globalThis, key)) throw new Error("Cannot remove global: " + key);
    }
    for (const key of ["Object", "Array", "Promise", "String", "Number", "Boolean", "Error",
        "TypeError", "RangeError", "ReferenceError", "SyntaxError", "EvalError", "URIError",
        "AggregateError", "Map", "Set", "WeakMap", "WeakSet", "RegExp", "JSON", "Math",
        "Reflect", "Proxy", "Symbol", "BigInt", "Date", "ArrayBuffer", "DataView", "Int8Array",
        "Uint8Array", "Uint8ClampedArray", "Int16Array", "Uint16Array", "Int32Array",
        "Uint32Array", "Float32Array", "Float64Array", "BigInt64Array", "BigUint64Array"]) {
        const value = globalThis[key];
        if (value === undefined) continue;
        if (value.prototype) Object.freeze(value.prototype);
        locked(globalThis, key, Object.freeze(value));
    }
    return {
        settle(id, response) {
            const slot = pending.get(id);
            pending.delete(id);
            if (response.status === "ok") {
                const value = has(response, "value") ? response.value : response.text;
                if (slot.origin && value !== null && typeof value === "object") {
                    if (slot.origin.name === "bash") {
                        const id = stringField(value, "output_id");
                        if (id && id.length <= 256 && !/[\u0000-\u001f\u007f\u2028\u2029]/.test(id))
                            slot.origin.id = id;
                    }
                    origins.set(value, slot.origin);
                }
                slot.resolve(value);
            } else {
                const e = new Error(response.message);
                if (has(response, "code")) e.code = response.code;
                if (has(response, "details")) e.details = response.details;
                slot.reject(e);
            }
        },
        returned(value) {
            if (value !== undefined) send("return", format(value, false));
        },
    };
})
