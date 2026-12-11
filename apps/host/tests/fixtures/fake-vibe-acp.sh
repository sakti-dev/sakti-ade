#!/bin/sh
set -eu
# Use -c (not python stdin) so ACP still owns the original stdin.
exec python3 -c "$(cat <<'PY'
import json
import os
import pathlib
import signal
import sys
import time
import tomllib

def receive():
    return json.loads(sys.stdin.readline())

def emit(**fields):
    print(json.dumps({"jsonrpc": "2.0", **fields}), flush=True)

def request(method):
    message = receive()
    assert message["jsonrpc"] == "2.0" and message["method"] == method
    return message["id"], message["params"]

def chunk(text, session="fixture-session"):
    emit(method="session/update", params={
        "sessionId": session,
        "update": {"sessionUpdate": "agent_message_chunk",
                   "content": {"type": "text", "text": text}},
    })

cwd = pathlib.Path.cwd()
home = pathlib.Path(os.environ["VIBE_HOME"])
assert cwd.name == "plan-cwd" and home == cwd.parent / "vibe-home"
config = tomllib.loads((home / "config.toml").read_text())
assert config["enabled_tools"] == ["re:^$"]
assert config["disabled_tools"] == ["*"]
assert config["enable_connectors"] is False and config["enable_mcp"] is False
assert json.loads(os.environ["VIBE_ENABLED_TOOLS"]) == ["re:^$"]

i, init = request("initialize")
assert init["protocolVersion"] == 1
emit(id=i, result={"protocolVersion": 1, "agentCapabilities": {}, "authMethods": []})
i, new = request("session/new")
assert new == {"cwd": str(cwd), "mcpServers": []}
emit(id=i, result={"sessionId": "fixture-session"})

i, prompt = request("session/prompt")
assert prompt["sessionId"] == "fixture-session"
blocks = prompt["prompt"]
assert blocks[-1]["type"] == "text"
text = blocks[-1]["text"]
if text == "  Remember Cedar.  ":
    assert len(blocks) == 1
    emit(id="permission-1", method="session/request_permission", params={"sessionId": "fixture-session"})
    assert receive() == {"jsonrpc": "2.0", "id": "permission-1",
                         "result": {"outcome": {"outcome": "cancelled"}}}
    emit(id="unsupported-1", method="fs/read_text_file", params={})
    assert receive()["error"]["code"] == -32601
    chunk("WRONG SESSION", "other")
    chunk("Stored ")
    deadline = time.monotonic() + 15
    while not (cwd / "continue-first").exists():
        assert time.monotonic() < deadline, "smoke did not release the held reply"
        time.sleep(0.1)
    chunk("Cedar.")
elif text == "Crash this child":
    chunk("failed partial")
    os.kill(os.getpid(), signal.SIGKILL)
elif text == "Unauthenticated":
    emit(id=i, error={"code": -32000, "message": "PRIVATE PROVIDER DETAIL"})
    sys.exit(0)
elif text in ("Interrupt this turn", "Graceful interruption"):
    (cwd / "active.pid").write_text(str(os.getpid()))
    chunk("unfinished partial" if text == "Interrupt this turn" else "graceful partial")
    # Exit on pipe closure if the OS abruptly kills the Host.
    sys.stdin.read()
    sys.exit(0)
elif text == "What was the label?":
    assert len(blocks) == 2 and blocks[0]["type"] == "text"
    prefix, history = blocks[0]["text"].split("\n", 1)
    assert prefix == "Prior conversation (JSON):"
    assert json.loads(history) == [
        {"role": "user", "text": "  Remember Cedar.  "},
        {"role": "assistant", "text": "Stored Cedar."},
    ]
    chunk("The label was Cedar.")
else:
    raise AssertionError("unexpected fixture prompt")
emit(id=i, result={"stopReason": "end_turn"})
PY
)"
