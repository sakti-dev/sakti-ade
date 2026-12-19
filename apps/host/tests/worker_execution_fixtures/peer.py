#!/usr/bin/env python3
"""Deterministic ACP 1 fixture, never reads auth or invokes a remote runtime."""
import json
import os
from pathlib import Path
import socket
import sys
import time
import traceback

base = Path(__file__).resolve().parent
def record_failure(kind, error, frames):
    with (base / "worker-error").open("a") as log:
        traceback.print_exception(kind, error, frames, file=log)
    sys.__excepthook__(kind, error, frames)

sys.excepthook = record_failure
fixture = (base / "mode").read_text()
codemode = os.environ.get("SAKTI_VIBE_CODEMODE_ONLY") == "1"
if not codemode:
    assert "worker-homes" in Path(os.environ["VIBE_HOME"]).parts
    assert "VIBE_DISABLED_TOOLS" not in os.environ
assert os.environ["VIBE_ENABLE_MCP"] == "false"
selected = {"model": "small", "mode": "ask"}


def options():
    return [{"type": "select", "id": name, "category": name, "name": name,
             "currentValue": selected[name], "options": [{"value": v, "name": v} for v in values]}
            for name, values in (("model", ["large", "small"]), ("mode", ["ask", "auto-approve"]))]


def send(data):
    print(json.dumps({"jsonrpc": "2.0", **data}), flush=True)


def ready():
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as peer:
        peer.connect(str(Path(os.environ["PYTHONPATH"]) / "mcp"))
        with peer.makefile("rwb", buffering=0) as stream:
            def send_frame(**frame):
                stream.write((json.dumps(dict(jsonrpc="2.0", **frame)) + "\n").encode())
            send_frame(id=1, method="initialize", params={"protocolVersion": "2025-06-18"})
            assert "result" in json.loads(stream.readline())
            send_frame(method="notifications/initialized")
            send_frame(id=2, method="_sakti/ready", params={"names": ["sakti_codemode"]})
            assert "result" in json.loads(stream.readline())

for line in sys.stdin:
    msg = json.loads(line)
    method = msg["method"]
    params = msg.get("params", {})
    if method == "initialize":
        result = {"protocolVersion": 1, "agentInfo": {"name": "@mistralai/mistral-vibe", "version": "3.2.1"}}
    elif method == "_auth/status":
        result = {"authenticated": True}
    elif method == "session/new":
        assert params["cwd"] == os.getcwd() and not params["mcpServers"]
        if codemode:
            ready()
        result = {"sessionId": "worker", "configOptions": options()}
    elif method == "session/set_config_option":
        assert params["sessionId"] == "worker"
        if fixture != "missing-mode" or params["configId"] != "mode":
            selected[params["configId"]] = params["value"]
        result = {"configOptions": options()}
    elif method == "session/prompt":
        assert selected == {"model": "large", "mode": "ask" if codemode else "auto-approve"}
        if (base / "chat-fixture").exists():
            prompt = (json.loads(params["prompt"][-1]["text"].split(": ", 1)[1]) if codemode
                      else "\n".join(part["text"] for part in params["prompt"]))
            task = json.JSONDecoder().raw_decode(prompt.split("Approved Work Slice (JSON): ", 1)[1])[0]
            with (base / "tasks").open("a") as log:
                print(json.dumps(task), file=log)
            (base / "sent").write_text(os.getcwd())
            if "worker_chat" not in task:
                gate = base / "hold-initial"
                deadline = time.monotonic() + 15
                while gate.exists() and time.monotonic() < deadline:
                    time.sleep(0.025)
                assert not gate.exists()
        else:
            (base / "sent").write_text(os.getcwd())
        assert fixture == "full_access" and params["sessionId"] == "worker"
        send({"method": "session/update", "params": {"sessionId": "worker",
              "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "Done"}}}})
        result = {"stopReason": "unexpected" if (base / "fail-turn").exists() else "end_turn"}
    elif method == "session/cancel":
        break
    else:
        raise AssertionError(method)
    send({"id": msg["id"], "result": result})
