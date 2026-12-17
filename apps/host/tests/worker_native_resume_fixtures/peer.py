"""Controlled native session peer only. No provider, tools, credentials or configuration."""
import json
import os
from pathlib import Path
import sys
import time
import uuid

adapter, scenario, debug_log = sys.argv[1:]
restore, create, prompt = {
    "codex": ("thread/resume", "thread/start", "turn/start"),
    "antigravity": ("session/resume", "session/new", "session/prompt"),
    "mistral-vibe": ("session/load", "session/new", "session/prompt"),
    "pi": ("switch_session", "new_session", "prompt"),
}[adapter]
cwd = os.getcwd()
os.umask(0o077)


def emit(**body):
    print(json.dumps(body), flush=True)


def receive():
    raw = sys.stdin.buffer.readline(262145)
    assert raw.endswith(b"\n") and len(raw) <= 262144
    request = json.loads(raw)
    with open(debug_log, "a", encoding="ascii") as log:
        log.write(request["method"] + "\n")
    return request


def record(identity):
    return {"adapter": adapter, "id": identity, "cwd": cwd}


if scenario not in ("legacy", "initial", "committed timeout", "runtime handoff", "stopped handoff"):
    if adapter == "mistral-vibe":
        emit(protocolVersion=1, agentInfo={"name": "@mistralai/mistral-vibe", "version": "3.2.1"},
             agentCapabilities={"loadSession": True})
    elif adapter == "antigravity":
        emit(protocolVersion=1, agentInfo={"name": "Antigravity ACP Server", "version": "1.5.29"},
             agentCapabilities={"sessionCapabilities": {"resume": {}}})
    else:
        emit(adapter=adapter)

request = receive()
directory = request.get("directory")
session = Path(directory) / "session" if directory else None
assert request["cwd"] == cwd
if request["method"] == restore:
    assert session is not None
    identity = request["id"]
    body = request["body"]
    if adapter == "pi":
        assert body == {"type": restore, "sessionPath": str(session)}
    elif adapter == "codex":
        assert body["method"] == restore
        assert body["params"]["threadId"] == identity and body["params"]["cwd"] == cwd
        assert "path" not in body["params"] and body["params"]["config"]["mcp_servers"] == {}
    else:
        assert body == {"method": restore, "params": {"sessionId": identity, "cwd": cwd, "mcpServers": []}}
    if scenario == "timeout":
        time.sleep(30)
        sys.exit(1)
    if scenario == "false missing":
        assert session.is_file()
        emit(state="missing", id=identity)
        assert not sys.stdin.buffer.read()
        sys.exit(0)
    if scenario in ("definitive missing", "duplicate missing"):
        assert not session.exists() and not list(session.parent.iterdir())
        emit(state="missing", id=identity)
        if scenario == "duplicate missing":
            assert not sys.stdin.buffer.read()
            sys.exit(0)
        request = receive()
        assert request["method"] == create and request["directory"] == directory
    else:
        assert json.loads(session.read_text()) == record(identity)
        if scenario == "foreign ID":
            identity = str(uuid.uuid4())
        if scenario == "busy":
            emit(state="busy", id=identity)
            sys.exit(0)
        if scenario == "historical permission":
            emit(state="request", id=identity)
            sys.exit(0)
        emit(state="history", id=identity, text="old-output-never-append")
else:
    assert request["method"] == create

if request["method"] == create:
    identity = str(uuid.uuid4())
    if session:
        with session.open("x") as f:
            json.dump(record(identity), f)

if adapter == "codex":
    native = {"id": identity, "cwd": cwd, "status": {"type": "idle"}, "turns": []}
elif adapter == "pi":
    native = {"sessionId": identity, "sessionFile": str(session), "isStreaming": False,
              "isCompacting": False, "autoCompactionEnabled": False, "pendingMessageCount": 0}
else:
    native = {"sessionId": identity, "busy": False}
emit(state="idle", id=identity, native=native, policy="wrong" if scenario == "policy" else "verified")
if scenario == "drift after ready":
    assert not sys.stdin.buffer.read()
    sys.exit(0)
request = receive()
assert request["method"] == prompt and request["id"] == identity
if scenario not in ("initial", "committed timeout", "recover timeout"):
    chat = request["chat"]
    assert chat["current"]["text"] == "second" and chat["current"]["sequence"] == 1
    if scenario in ("definitive missing", "legacy", "runtime handoff", "stopped handoff"):
        first = "[User stopped this reply; partial output follows.]\nfirst" if scenario == "stopped handoff" else "first"
        assert chat["prior"] == [{"user": None, "assistant": first}]
    else:
        assert "prior" not in chat
emit(state="reply", text="first" if scenario == "initial" else "second reply")
assert not sys.stdin.buffer.read()
