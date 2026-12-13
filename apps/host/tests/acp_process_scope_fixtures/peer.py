#!/usr/bin/env python3
"""Controlled ACP peer. Never starts a real adapter or uses credentials."""
import json
import os
from pathlib import Path
import sys
import time

root = Path(sys.argv[1]) if sys.argv[0] == "-c" else Path(__file__).resolve().parents[6]
group = Path("/proc/self/cgroup").read_text()
records = list((root / "acp-scopes").glob("worker-*.json"))
if records:
    record = json.loads(records[0].read_text())
    assert record["invocation"] and not record["empty"]
    if (root / "require-membership").exists():
        assert group.strip() == "0::" + record["group"]


def mark(name):
    assert Path("/proc/self/cgroup").read_text() == group
    tmp = root / (name + ".tmp")
    tmp.write_text(str(os.getpid()))
    tmp.rename(root / name)


mark("provider")
if os.fork() == 0:
    mark("child")
    if os.fork() == 0:
        mark("grandchild")
    time.sleep(75)
    os._exit(0)
deadline = time.monotonic() + 5
while not (root / "grandchild").exists():
    assert time.monotonic() < deadline
    time.sleep(0.01)
if sys.argv[0] == "-c":
    time.sleep(75)
    sys.exit(0)
base = Path(__file__).resolve().parent
fixture = (base / "mode").read_text()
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
        result = {"sessionId": "worker", "configOptions": options()}
    elif method == "session/set_config_option":
        assert params["sessionId"] == "worker"
        if fixture != "missing-mode" or params["configId"] != "mode":
            selected[params["configId"]] = params["value"]
        result = {"configOptions": options()}
    elif method == "session/prompt":
        assert selected == {"model": "large", "mode": "auto-approve"}
        assert params["sessionId"] == "worker"
        mark("prompt")
        time.sleep(75)
        break
    elif method == "session/cancel":
        break
    else:
        raise AssertionError(method)
    send({"id": msg["id"], "result": result})
