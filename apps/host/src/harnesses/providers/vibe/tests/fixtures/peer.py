#!/usr/bin/env python3
"""Deterministic ACP peer, not a simulation of stock Vibe conformance."""
import json
import os
from pathlib import Path
import subprocess
import sys
import traceback
import uuid

cwd = Path.cwd()
root = cwd.parents[3]

def record_failure(kind, error, frames):
    with (root / "peer-error").open("a") as log:
        traceback.print_exception(kind, error, frames, file=log)

sys.excepthook = record_failure
home = Path(os.environ["VIBE_HOME"])
native = home.parent.parent.name == "mistral-vibe"
scenario = "ready" if native else (root / "scenario").read_text()
enabled = scenario in ("ready", "cold", "gone")
store = root / "worker-native" / cwd.name
sid = (root / "prior").read_text() if (root / "prior").exists() else None
mode = "ask"
assert home.parent.name == "worker-homes" and home != root / "vibe-home"
assert os.environ["VIBE_ENABLE_CONNECTORS"] == "false"
assert os.environ["VIBE_EXPERIMENTAL_ENABLE_REMOTE_PLUGINS"] == "false"
assert os.environ["VIBE_EXPERIMENTAL_ENABLE_REGISTRY_SKILLS"] == "false"
assert os.environ["VIBE_EXPERIMENTAL_TARGET_RUNTIME"] == "false"
assert os.environ["VIBE_DISABLED_SKILLS"] == '["*"]'
assert not any(k.startswith("VIBE_MCP_SERVERS") for k in os.environ)
assert os.environ["VIBE_ENABLE_MCP"] == ("true" if enabled else "false")
if native:
    assert str(store) in (home / "config.toml").read_text()
if enabled:
    assert Path(os.environ["HOME"]) == home
    assert json.loads(os.environ["VIBE_DISABLED_TOOLS"]) == ["grep"]
    allowed = json.loads(os.environ["VIBE_ENABLED_TOOLS"])
    assert allowed == [
        "read_file", "edit", "write_file", "bash",
        "codedb_codedb_context", "codedb_codedb_explain", "codedb_codedb_callpath",
        "codedb_codedb_list_dir", "codedb_codedb_status", "codedb_codedb_search",
        "codedb_codedb_symbol", "codedb_codedb_callers", "codedb_codedb_outline",
        "codedb_codedb_read",
    ]
else:
    assert "VIBE_DISABLED_TOOLS" not in os.environ and "VIBE_ENABLED_TOOLS" not in os.environ


def emit(**data):
    print(json.dumps(dict(jsonrpc="2.0", **data)), flush=True)


def chunk(kind, text):
    update = dict(sessionUpdate=kind, content=dict(type="text", text=text))
    emit(method="session/update", params=dict(sessionId=sid, update=update))


def options():
    return [dict(id=k, name=k, category=k, type="select", currentValue=v,
                 options=[dict(value=x, name=x) for x in choices])
            for k, v, choices in [("mode", mode, ["ask", "auto-approve"]),
                                  ("model", "selected", ["selected"]),
                                  ("thinking", "high", ["high"])]]


def invoke(server):
    if scenario == "cold":
        (cwd / "cold").touch()
    frames = [
        dict(id=1, method="initialize", params=dict(protocolVersion="2025-06-18",
             capabilities={}, clientInfo=dict(name="fixture", version="1"))),
        dict(method="notifications/initialized"),
        dict(id=2, method="tools/list"),
        dict(id=3, method="tools/call", params=dict(name="codedb_read", arguments={"path": "sentinel"})),
    ]
    wire = "".join(json.dumps(dict(jsonrpc="2.0", **frame)) + "\n" for frame in frames)
    # This peer deliberately stays in the Worker's process group. Stock
    # mcp 2.3.0 would request a new session, which containment denies.
    child = subprocess.run([server["command"], *server["args"]], input=wire, text=True,
                           env={"PATH": os.environ["PATH"]}, capture_output=True,
                           timeout=5, check=True)
    replies = [json.loads(line) for line in child.stdout.splitlines()]
    assert [r["id"] for r in replies] == [1, 2, 3]
    assert [server["name"] + "_" + t["name"] for t in replies[1]["result"]["tools"]] == allowed[4:]
    result = replies[2]["result"]
    assert result["isError"] == (scenario == "cold")
    text = result["content"][0]["text"]
    if scenario == "cold":
        assert text == "index_not_ready"
        text = (cwd / "sentinel").read_text()
    assert text == (cwd / "sentinel").read_text() and text
    with (root / "calls").open("a") as f:
        f.write(opened + "\n")


for line in sys.stdin:
    req = json.loads(line)
    method, params = req["method"], req["params"]
    with (root / "trace").open("a") as f:
        f.write(method + "\n")
    if method == "initialize":
        result = dict(protocolVersion=1, agentInfo=dict(name="@mistralai/mistral-vibe", version="3.2.1"),
                      agentCapabilities=dict(loadSession=True, sessionCapabilities={"list": {}}))
    elif method == "_auth/status":
        result = dict(authenticated=True)
    elif method == "session/list":
        assert native
        result = dict(sessions=[dict(sessionId=sid, cwd=str(cwd))] if sid else [])
    elif method in ("session/new", "session/load"):
        opened = method.split("/")[1]
        assert params["cwd"] == str(cwd)
        servers = params["mcpServers"]
        assert servers == ([dict(type="stdio", name="codedb", command=str(root / "test bridge"),
                                 args=[str(cwd), "one literal; $HOME"], env=[])] if enabled else [])
        if opened == "new":
            assert sid is None
            sid = str(uuid.uuid4())
            if native:
                assert (root / "create").exists()
                path = store / f"session_fixture_{sid[:8]}"
                path.mkdir()
                (path / "meta.json").write_text(json.dumps(dict(session_id=sid, total_messages=2,
                    environment=dict(working_directory=str(cwd)))))
                (path / "messages.jsonl").write_text('{"role":"user"}\n{"role":"assistant"}\n')
            result = dict(sessionId=sid, configOptions=options())
        else:
            assert native and params["sessionId"] == sid
            chunk("user_message_chunk", "old user")
            chunk("agent_message_chunk", "PRIVATE_REPLAY")
            result = dict(configOptions=options())
    elif method == "session/set_config_option":
        assert params == dict(sessionId=sid, configId="mode", value="auto-approve")
        mode = params["value"]
        result = dict(configOptions=options())
    elif method == "session/prompt":
        assert (root / "dispatch").exists() and mode == "auto-approve"
        assert params["sessionId"] == sid
        prompt = params["prompt"][0]["text"]
        assert ("Use CodeDB first for navigation in this worktree:" in prompt) == enabled
        assert "PRIVATE_REPLAY" not in prompt
        assert ("CURRENT_ONLY" in prompt) == (opened == "load")
        if enabled:
            assert "codedb_codedb_context" in prompt and "scoped literal search" in prompt
            try:
                invoke(servers[0])
                assert scenario != "gone"
            except FileNotFoundError as exc:
                assert scenario == "gone" and exc.filename == servers[0]["command"]
                assert (cwd / "sentinel").read_text()
        if not native:
            chunk("agent_message_chunk", scenario)
        result = dict(stopReason="end_turn")
    else:
        raise AssertionError(method)
    emit(id=req["id"], result=result)
