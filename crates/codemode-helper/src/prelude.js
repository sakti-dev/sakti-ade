// This factory and its private callbacks are never reachable through globalThis.
((names, native) => {
    "use strict";
    const { call, emit, get, put, stop, close } = native;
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
            const result = call(kind, name, encoded);
            // A successful admission returns a tagged decimal ID; all other results are local rejections.
            if (result[0] !== "#") throw err(result, "call_limit");
            pending.set(Number(result.slice(1)), { resolve, reject });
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
    expose("text", value => { if (value !== undefined) send("", format(value, false)); });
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
                slot.resolve(has(response, "value") ? response.value : response.text);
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
