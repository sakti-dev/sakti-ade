#!/usr/bin/env python3
"""Controlled native Pi RPC and singleton MCP client. No account or provider network."""
import json
import os
import socket
import sys
from pathlib import Path

model = {"provider":"fixture","id":"large","name":"Large"}
thinking_level = "off"
assert "--no-builtin-tools" in sys.argv and "--no-extensions" in sys.argv
assert "--offline" in sys.argv and os.environ["SAKTI_PI_CODEMODE_ONLY"] == "1"
assert Path(os.environ["SAKTI_PI_LIFECYCLE_EXTENSION"]).name == "lifecycle.mjs"

def send(value):
    print(json.dumps(value), flush=True)

def rpc(method, params):
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s:
        s.connect(os.environ["SAKTI_LIFECYCLE_SOCKET"])
        with s.makefile("rwb", buffering=0) as f:
            def tx(**p):
                f.write((json.dumps({"jsonrpc":"2.0",**p})+"\n").encode())
            tx(id=1,method="initialize",params={"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"sakti-pi","version":"1"}})
            assert "result" in json.loads(f.readline())
            tx(method="notifications/initialized")
            tx(id=2,method=method,params=params)
            return json.loads(f.readline())["result"]

for line in sys.stdin:
    r=json.loads(line); op=r["type"]; result={}
    if op=="get_available_models":
        result={"models":[model]}
    elif op=="get_state":
        assert [t["name"] for t in rpc("tools/list",{})["tools"]] == ["sakti_codemode"]
        rpc("_sakti/ready",{"names":["sakti_codemode"]})
        result={"model":model,"isStreaming":False,"isCompacting":False,"pendingMessageCount":0,"sessionId":"fixture-pi-session","thinkingLevel":thinking_level}
    elif op=="set_model":
        assert (r["provider"],r["modelId"])==("fixture","large")
    elif op=="set_thinking_level":
        thinking_level=r["level"]
        send({"type":"thinking_level_changed","thinkingLevel":thinking_level})
    elif op=="prompt":
        assert "sakti_codemode" in r["message"]
        assert r["message"].count("Code Mode via sakti_codemode:") == 1
        assert "await codedb.context(" in r["message"]
        assert r["message"].index("Code Mode via") < r["message"].index("Completed Host exchanges (JSON):") < r["message"].index("Current user message (JSON string):")
    else:
        assert op in ("set_auto_compaction","set_auto_retry")
    send({"type":"response","id":r["id"],"command":op,"success":True,"data":result})
    if op=="prompt":
        send({"type":"tool_execution_start","toolName":"sakti_codemode"})
        out=rpc("tools/call",{"name":"sakti_codemode","arguments":{"code":Path(sys.argv[0]).with_suffix(".js").read_text()}})
        assert not out["isError"] and "wave4-worker-ok" in out["content"][0]["text"],out
        send({"type":"tool_execution_end","toolName":"sakti_codemode"})
        send({"type":"message_end","message":{"role":"assistant","provider":"fixture","model":"large","stopReason":"stop","content":[{"type":"text","text":"pi peer complete"}]}})
        send({"type":"agent_end"})
