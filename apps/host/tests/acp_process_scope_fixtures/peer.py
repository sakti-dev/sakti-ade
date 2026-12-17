#!/usr/bin/env python3
"""Controlled ACP peer. Never starts a real adapter or uses credentials."""
import json
import os
from pathlib import Path
import shutil
import subprocess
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


def lifecycle_access(params):
    access = params["_meta"]["saktiTools"]
    assert access["version"] == 1
    bound = {"sessionId": "worker", "binding": access["binding"]}
    serial = 4100

    def rpc(method, data, code=None):
        nonlocal serial
        serial += 1
        send({"id": serial, "method": method, "params": data})
        response = json.loads(sys.stdin.readline())
        assert response["id"] == serial
        if code is not None:
            assert response["error"]["code"] == code
            return None
        return response["result"]

    catalog = rpc(access["list"], bound)
    assert {tool["name"] for tool in catalog["tools"]} == {
        "message_leader", "complete_task", "update_todos", "manage_script", "tool_search", "tool_call"
    }
    report = {"report": "scoped worker report",
              "evidence": [{"check": "fixture", "result": "no repository writes"}]}
    rpc(access["call"], dict(bound, name="get_verify_findings", arguments={}), -32602)
    rpc(access["call"], dict(bound, binding="foreign-operation", name="complete_task",
                             arguments=report), -32602)
    direct = rpc(access["call"], dict(bound, name="complete_task", arguments=report))
    assert direct == {"recorded": True, "verificationRequired": True}
    proxy = {"name": "complete_task", "arguments": report}
    assert rpc(access["call"], dict(bound, name="tool_call", arguments=proxy)) == direct
    mark("lifecycle-report")
    send({"method": "session/update", "params": {"sessionId": "worker",
         "update": {"sessionUpdate": "agent_message_chunk",
                    "content": {"type": "text", "text": "Report complete."}}}})


def codedb(expect_success):
    command = shutil.which("sakti-tool")
    assert command and Path(command).parent.is_absolute()
    args = ["call", "codedb_read", json.dumps({"path": "tracked"})]
    result = subprocess.run([command, *args], capture_output=True, check=False, timeout=30)
    if expect_success:
        assert result.returncode == 0, result.stderr.decode(errors="replace")[:256]
        reply = json.loads(result.stdout)
        assert reply.get("isError", False) is False
        assert reply["content"] == [{"type": "text", "text": "base\n"}]
    else:
        assert result.returncode != 0


for line in sys.stdin:
    msg = json.loads(line)
    method = msg["method"]
    params = msg.get("params", {})
    if method == "initialize":
        result = {"protocolVersion": 1, "agentInfo": {"name": "@mistralai/mistral-vibe", "version": "3.2.1"}}
        if fixture in ("lifecycle-scope", "lifecycle-codedb"):
            result["agentCapabilities"] = {"_meta": {"saktiTools": 1}}
    elif method == "_auth/status":
        result = {"authenticated": True}
    elif method == "session/new":
        assert params["cwd"] == os.getcwd() and not params["mcpServers"]
        if fixture == "lifecycle-codedb":
            codedb(False)  # no authority before the durable prompt dispatch fence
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
        if fixture in ("lifecycle-scope", "lifecycle-codedb"):
            if fixture == "lifecycle-codedb":
                assert "sakti-tool" in params["prompt"][0]["text"]
                codedb(True)
                codedb(True)
            else:
                # A lifecycle grant alone must not activate CodeDB.
                assert "sakti-tool call codedb_" not in params["prompt"][0]["text"]
            lifecycle_access(params)
            result = {"stopReason": "end_turn"}
        else:
            time.sleep(75)
            break
    elif method == "session/cancel":
        break
    else:
        raise AssertionError(method)
    send({"id": msg["id"], "result": result})
