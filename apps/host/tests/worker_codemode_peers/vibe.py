#!/usr/bin/env python3
import json, os, socket, sys
from pathlib import Path
mode = Path(sys.argv[0]).with_suffix(".mode").read_text().strip()

def send(o):
    sys.stdout.write(json.dumps(o) + "\n")
    sys.stdout.flush()

def mcp_rpc(method, params):
    sock_path = Path(os.environ["PYTHONPATH"]) / "mcp"
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    s.connect(str(sock_path))
    f = s.makefile("rwb", buffering=0)
    def req(msg):
        f.write((json.dumps(msg) + "\n").encode())
    def recv():
        raw = f.readline()
        return json.loads(raw.decode()) if raw else None
    req({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
        "protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"sakti-vibe","version":"1"}}})
    r1 = recv()
    assert r1["id"] == 1 and "result" in r1
    req({"jsonrpc":"2.0","method":"notifications/initialized"})
    req({"jsonrpc":"2.0","id":2,"method":method,"params":params})
    r2 = recv()
    s.close()
    return r2

# Verify strict Code Mode profile environment and singleton catalog.
assert os.environ.get("SAKTI_VIBE_WORKFLOW_BRIDGE") == "1"
assert os.environ.get("SAKTI_VIBE_CODEMODE_ONLY") == "1"
assert os.environ.get("VIBE_ENABLE_MCP") == "false"
assert os.environ.get("VIBE_ENABLE_CONNECTORS") == "false"
assert os.environ.get("VIBE_ENABLED_TOOLS") == '["re:^$"]'
assert os.environ.get("VIBE_DISABLED_TOOLS") == '["*"]'
vibe_home = Path(os.environ["VIBE_HOME"])
cfg_toml = (vibe_home / "config.toml").read_text()
assert "enable_mcp = false" in cfg_toml and "re:^$" in cfg_toml
tools = json.loads((Path(os.environ["PYTHONPATH"]) / "tools.json").read_text())
assert [t["name"] for t in tools] == ["sakti_codemode"]

session_id = "vibe-sess-1"
model = "large"

def config_options():
    current_mode = "auto-approve" if mode == "auto_approve_mode" else "default"
    return [
        {"id": "model", "name": "Model", "category": "model", "type": "select",
          "currentValue": model, "options": [{"value": "large", "name": "Large"}]},
        {"id": "mode", "name": "Mode", "category": "mode", "type": "select",
          "currentValue": current_mode, "options": [{"value": current_mode, "name": current_mode}]},
    ]

for line in sys.stdin:
    req = json.loads(line)
    mid, meth, p = req["id"], req["method"], req.get("params") or {}
    if meth == "initialize":
        agent_name = "other" if mode == "wrong_agent_name" else "@mistralai/mistral-vibe"
        send({"jsonrpc": "2.0", "id": mid, "result": {
            "protocolVersion": 1,
            "agentInfo": {"name": agent_name, "version": "3.2.1"},
            "agentCapabilities": {"_meta": {"saktiTools": 1}},
        }})
    elif meth == "_auth/status":
        send({"jsonrpc": "2.0", "id": mid, "result": {"authenticated": True, "configError": None}})
    elif meth == "session/new":
        assert p == {"cwd": os.getcwd(), "mcpServers": []}
        if mode == "wrong_ready_name":
            r = mcp_rpc("_sakti/ready", {"names": ["read"]})
            assert r is None or "error" in r
        elif mode != "missing_ready":
            r = mcp_rpc("_sakti/ready", {"names": ["sakti_codemode"]})
            assert "result" in r, r
        send({"jsonrpc": "2.0", "id": mid, "result": {"sessionId": session_id, "configOptions": config_options()}})
    elif meth == "session/set_config_option":
        if p["configId"] == "model":
            model = p["value"]
        send({"jsonrpc": "2.0", "id": mid, "result": {"configOptions": config_options()}})
    elif meth == "session/prompt":
        prompt_text = "\n".join(b["text"] for b in p["prompt"])
        assert "sakti_codemode" in prompt_text
        assert "Sakti tools: none" not in prompt_text
        if mode == "captain_ok":
            assert "<sakti_project_onboarded" in prompt_text
            assert prompt_text.count("Code Mode via sakti_codemode:") == 1
            assert "await codedb.context(" in prompt_text
            assert prompt_text.index("Code Mode via") < prompt_text.index("Completed Host exchanges (JSON):") < prompt_text.index("Current user message (JSON string):")
        call_res = mcp_rpc("tools/call", {
            "name": "sakti_codemode",
            "arguments": {"code": Path(sys.argv[0]).with_suffix(".js").read_text() if mode=="worker" else 'return await read({path:"note.txt"})'},
        })
        assert "result" in call_res and call_res["result"].get("isError") is False, call_res
        out_text = call_res["result"]["content"][0]["text"]
        assert ("wave4-worker-ok" if mode=="worker" else "codex-vibe-ok") in out_text, out_text
        if mode in ("captain_ok","worker"):
            send({"jsonrpc": "2.0", "method": "session/update", "params": {
                "sessionId": session_id,
                "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "VIBE_OK:codex-vibe-ok"}},
            }})
        elif mode == "verify_suppressed_text":
            send({"jsonrpc": "2.0", "method": "session/update", "params": {
                "sessionId": session_id,
                "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "SHOULD_NOT_STREAM"}},
            }})
        send({"jsonrpc": "2.0", "id": mid, "result": {"stopReason": "end_turn"}})
