#!/usr/bin/env python3
import json, os, socket, sys, traceback
from pathlib import Path
mode = Path(sys.argv[0]).with_suffix(".mode").read_text().strip()
err_path = Path(sys.argv[0]).with_suffix(".err")
if sys.argv[1:] == ["debug", "models", "--bundled"]:
    print(json.dumps({"models": [{"slug": "gpt-6-luna", "shell_type": "shell_command",
        "tool_mode": "auto", "apply_patch_tool_type": "freeform",
        "experimental_supported_tools": ["apply_patch"], "supports_search_tool": True,
        "multi_agent_version": "v2"}]}))
    sys.exit(0)

def send(o):
    sys.stdout.write(json.dumps(o) + "\n")
    sys.stdout.flush()

def parse_session_cfg():
    cfg = {}
    for i, arg in enumerate(sys.argv):
        if arg == "-c":
            key, v = sys.argv[i + 1].split("=", 1)
            node = cfg
            parts = key.split(".")
            for part in parts[:-1]:
                node = node.setdefault(part, {})
            node[parts[-1]] = json.loads(v)
    return cfg

def mcp_rpc(sock_path, calls):
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    s.connect(str(sock_path))
    f = s.makefile("rwb", buffering=0)
    def req(msg):
        f.write((json.dumps(msg) + "\n").encode())
    def recv():
        raw = f.readline()
        return json.loads(raw.decode()) if raw else None
    req({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
        "protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"fake-codex","version":"1"}}})
    r1 = recv()
    assert r1["id"] == 1 and "result" in r1
    req({"jsonrpc":"2.0","method":"notifications/initialized"})
    out = []
    for idx, (method, params) in enumerate(calls, start=2):
        req({"jsonrpc":"2.0","id":idx,"method":method,"params":params})
        out.append(recv())
    s.close()
    return out

try:
    session_cfg = parse_session_cfg()
    mcp_socket = Path(session_cfg["mcp_servers"]["sakti"]["command"]).parent / "mcp"
    listed_tools = None

    for line in sys.stdin:
        m = json.loads(line)
        meth, mid, p = m.get("method"), m.get("id"), m.get("params") or {}
        if meth == "initialize":
            assert "--strict-config" in sys.argv
            send({"id": mid, "result": {"codexHome": os.environ["CODEX_HOME"],
                "platformFamily": "unix", "platformOs": "linux",
                "userAgent": "codex/0.176.0 (fixture)"}})
            if mode == "other_startup_status":
                send({"method": "mcpServer/startupStatus/updated", "params": {"name": "rogue", "status": "ready"}})
            else:
                send({"method": "mcpServer/startupStatus/updated", "params": {"name": "sakti", "status": "ready"}})
        elif meth == "account/read":
            send({"id": mid, "result": {"account": {"type": "chatgpt"}, "requiresOpenaiAuth": True,
                "userId": "usr", "workspaceRouting": {"chatgptAccountId": "ws"}}})
        elif meth == "model/list":
            send({"id": mid, "result": {"data": [{"id": "gpt-6-luna", "displayName": "Luna", "hidden": False,
                "supportedReasoningEfforts": [{"reasoningEffort": "low"}]}], "nextCursor": None}})
        elif meth == "config/read":
            assert p.get("includeLayers") is True
            cfg = json.loads(json.dumps(session_cfg))
            cfg["tools"] = {"web_search": None}
            origin_meta = {"name": {"type": "sessionFlags"}, "version": "sha256:fixture"}
            origins = {
                "tools.update_plan.enabled": origin_meta,
                "tools.experimental_request_user_input.enabled": origin_meta,
            }
            layers = [{"name": {"type": "sessionFlags"}, "version": "sha256:fixture", "config": session_cfg}]
            send({"id": mid, "result": {"config": cfg, "origins": origins, "layers": layers}})
        elif meth == "thread/start":
            cfg = p["config"]
            cat = json.loads(Path(cfg["model_catalog_json"]).read_text())
            model_entry = cat["models"][0]
            assert model_entry["shell_type"] == "disabled"
            assert model_entry["supports_search_tool"] is False
            assert model_entry["multi_agent_version"] == "disabled"
            assert model_entry["apply_patch_tool_type"] is None
            expected_ws = "disabled" if mode.startswith(("verify_", "worker")) else "live"
            assert cfg["web_search"] == expected_ws, (mode, cfg["web_search"])
            res = mcp_rpc(mcp_socket, [("tools/list", {})])[0]
            assert "result" in res, res
            listed_tools = res["result"]["tools"]
            assert [t["name"] for t in listed_tools] == ["sakti_codemode"]
            send({"id": mid, "result": {"thread": {"id": "t1", "cwd": p["cwd"], "ephemeral": True},
                "cwd": p["cwd"], "model": p["model"] or "gpt-6-luna", "modelProvider": "openai",
                "reasoningEffort": "low", "approvalPolicy": "never", "approvalsReviewer": "user",
                "sandbox": {"type": "readOnly", "networkAccess": False}}})
        elif meth == "mcpServerStatus/list":
            assert "serverName" not in p
            if mode == "extra_mcp_tool":
                tools = {"sakti_codemode": {"name": "sakti_codemode"}, "read": {"name": "read"}}
                data = [{"name": "sakti", "toolsError": None, "tools": tools}]
            elif mode == "extra_mcp_server":
                data = [
                    {"name": "sakti", "toolsError": None, "tools": {"sakti_codemode": {"name": "sakti_codemode"}}},
                    {"name": "rogue", "toolsError": None, "tools": {}},
                ]
            else:
                data = [{"name": "sakti", "toolsError": None, "tools": {"sakti_codemode": {"name": "sakti_codemode"}}}]
            send({"id": mid, "result": {"data": data, "nextCursor": None}})
        elif meth == "turn/start":
            if mode == "turn_start_rejected":
                send({"id": mid, "error": {"code": -32001, "message": "rejected before acceptance"}})
                continue
            prompt_text = "\n".join(item["text"] for item in p["input"])
            assert "sakti_codemode" in prompt_text
            assert "Sakti tools: none" not in prompt_text
            if mode == "captain_ok":
                assert "<sakti_project_onboarded" in prompt_text
                assert prompt_text.count("Code Mode via sakti_codemode:") == 1
                assert "await codedb.context(" in prompt_text
                assert prompt_text.index("Code Mode via") < prompt_text.index("Completed Host exchanges (JSON):") < prompt_text.index("Current user message (JSON string):")
            send({"id": mid, "result": {"turn": {"id": "u1", "status": "inProgress"}}})
            if mode == "forbidden_shell_item":
                send({"method": "item/started", "params": {"threadId": "t1", "turnId": "u1",
                    "item": {"id": "c1", "type": "commandExecution"}}})
                continue
            if mode == "forbidden_mcp_tool_item":
                send({"method": "item/started", "params": {"threadId": "t1", "turnId": "u1",
                    "item": {"id": "m1", "type": "mcpToolCall", "server": "sakti", "tool": "read"}}})
                continue
            if mode == "verify_web_search_denied":
                send({"method": "item/started", "params": {"threadId": "t1", "turnId": "u1",
                    "item": {"id": "w1", "type": "webSearch"}}})
                continue
            if mode == "captain_ok":
                send({"method": "item/started", "params": {"threadId": "t1", "turnId": "u1",
                    "item": {"id": "w1", "type": "webSearch"}}})
                send({"method": "item/completed", "params": {"threadId": "t1", "turnId": "u1",
                    "item": {"id": "w1", "type": "webSearch"}}})
            send({"method": "item/started", "params": {"threadId": "t1", "turnId": "u1",
                "item": {"id": "cm1", "type": "mcpToolCall", "server": "sakti", "tool": "sakti_codemode"}}})
            call_res = mcp_rpc(mcp_socket, [("tools/call", {
                "name": "sakti_codemode",
                "arguments": {"code": Path(sys.argv[0]).with_suffix(".js").read_text() if mode=="worker" else 'return await read({path:"note.txt"})'},
            })])[0]
            assert "result" in call_res and call_res["result"].get("isError") is False, call_res
            out_text = call_res["result"]["content"][0]["text"]
            assert ("wave4-worker-ok" if mode=="worker" else "codex-vibe-ok") in out_text, out_text
            send({"method": "item/completed", "params": {"threadId": "t1", "turnId": "u1",
                "item": {"id": "cm1", "type": "mcpToolCall", "server": "sakti", "tool": "sakti_codemode"}}})
            if mode in ("captain_ok","worker"):
                send({"method": "item/agentMessage/delta", "params": {"threadId": "t1", "turnId": "u1",
                    "itemId": "msg1", "delta": "CODEX_OK:codex-vibe-ok"}})
            elif mode == "verify_suppressed_text":
                send({"method": "item/agentMessage/delta", "params": {"threadId": "t1", "turnId": "u1",
                    "itemId": "msg1", "delta": "SHOULD_NOT_STREAM"}})
            send({"method": "turn/completed", "params": {"threadId": "t1", "turn": {"id": "u1", "status": "completed", "error": None}}})
except Exception:
    err_path.write_text(traceback.format_exc())
    raise
