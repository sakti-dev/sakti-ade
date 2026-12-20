#!/usr/bin/env python3
"""Deterministic ACP peer for the assembled services smoke test, without credentials."""
import json
import sys
import os
import socket
import time
import traceback
from pathlib import Path
import tomllib

home = Path(os.environ["VIBE_HOME"])
root = home.parent.parent
def record_failure(kind, error, frames):
    with (root / "peer-error").open("a") as log:
        traceback.print_exception(kind, error, frames, file=log)
    sys.__excepthook__(kind, error, frames)

sys.excepthook = record_failure
config = tomllib.loads((home / "config.toml").read_text())
assert config["enabled_tools"] == ["re:^$"] and config["disabled_tools"] == ["*"]
assert not config["enable_connectors"] and not config["enable_mcp"]
assert json.loads(os.environ["VIBE_ENABLED_TOOLS"]) == ["re:^$"]
assert json.loads(os.environ["VIBE_DISABLED_TOOLS"]) == ["*"]
assert os.environ["VIBE_ENABLE_CONNECTORS"] == os.environ["VIBE_ENABLE_MCP"] == "false"
codemode = os.environ.get("SAKTI_VIBE_CODEMODE_ONLY") == "1"
settings = {"model": "small", "reasoning_effort": "low"}


def mcp_rpc(method, params):
    sock_path = Path(os.environ["PYTHONPATH"]) / "mcp"
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s:
        s.connect(str(sock_path))
        with s.makefile("rwb", buffering=0) as f:
            def tx(msg):
                f.write((json.dumps(msg) + "\n").encode())
            tx({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "protocolVersion": "2025-06-18", "capabilities": {},
                "clientInfo": {"name": "sakti-vibe", "version": "1"}}})
            r1 = json.loads(f.readline().decode())
            assert r1["id"] == 1 and "result" in r1
            tx({"jsonrpc": "2.0", "method": "notifications/initialized"})
            tx({"jsonrpc": "2.0", "id": 2, "method": method, "params": params})
            raw = f.readline()
            return json.loads(raw.decode()) if raw else None


def options():
    return [dict(id=k, type="select", category=k, currentValue=settings[k],
                 options=[dict(value=v, name=v) for v in values])
            for k, values in [("model", ["small", "large"]), ("reasoning_effort", ["low", "high"])]]


def send(value):
    print(json.dumps(value), flush=True)

for line in sys.stdin:
    request = json.loads(line)
    method = request.get('method')
    ident = request.get('id')
    with (root / "events").open("a") as log:
        print(json.dumps(dict(request, pid=os.getpid(), settings=settings)), file=log)
    if method == 'initialize':
        assert request["params"]["clientCapabilities"] == {}
        version = "0.0.0" if (root / "incompatible").exists() else "3.2.1"
        result = {"protocolVersion": 1, "agentInfo": {"name": "@mistralai/mistral-vibe", "version": version},
                  "agentCapabilities": {"_meta": {"saktiTools": 1}}}
    elif method == "_auth/status":
        result = {"authenticated": not (root / "require-auth").exists(), "configError": None}
    elif method == 'session/new':
        assert request["params"] == {"cwd": os.getcwd(), "mcpServers": []}
        if (root / "require-auth").exists():
            send({"jsonrpc": "2.0", "id": ident, "error": {"code": -32000, "message": "auth"}})
            continue
        if codemode:
            ready = mcp_rpc("_sakti/ready", {"names": ["sakti_codemode"]})
            assert ready and "result" in ready, ready
        result = {"sessionId": "services-test", "configOptions": options()}
    elif method == "session/set_config_option":
        if not (root / "ignore-options").exists():
            settings[request["params"]["configId"]] = request["params"]["value"]
        result = {"configOptions": options()}
    elif method == 'session/prompt':
        text = '\n'.join(block.get('text', '') for block in request['params']['prompt'])
        last = request["params"]["prompt"][-1]["text"]
        if ": " in last and last.split(": ", 1)[1].startswith('"'):
            current = json.loads(last.split(": ", 1)[1])
        else:
            current = last
        if current.startswith("hold:"):
            answer = "Partial " + current
        elif current == "timeline:projects" and codemode:
            send({'jsonrpc': '2.0', 'method': 'session/update', 'params': {'sessionId': 'services-test', 'update': {'sessionUpdate': 'agent_message_chunk', 'content': {'type': 'text', 'text': 'Checking the available projects.'}}}})
            result = mcp_rpc("tools/call", {"name": "sakti_codemode", "arguments": {
                "label": "List projects",
                "code": "return await tools.project_list({});",
            }})
            assert result and "result" in result and not result["result"].get("isError"), result
            answer = "Project check finished."
        elif current.startswith("follow:"):
            answer = "Complete " + current
            hold = root / "hold-draft"
            if current == "follow:first" and hold.exists():
                parent = os.getppid()
                (root / "reached-draft").touch()
                end = time.monotonic() + 18
                while hold.exists():
                    if os.getppid() != parent or time.monotonic() > end:
                        sys.exit(1)
                    time.sleep(.02)
                if codemode:
                    res = mcp_rpc("tools/call", {"name": "sakti_codemode", "arguments": {
                        "code": 'return await tools.propose_specification({markdown:"Superseded Leader draft.",projects:[]});'
                    }})
                    assert res and "result" in res, res
        elif current in ("Implement the shared API and desktop feature with a shared acceptance check.",
                         "Implement the shared change in API and Desktop"):
            if codemode:
                code = """
                const listed = await tools.project_list({});
                const projects = (listed.projects || []).map(p => ({project_id: p.project_id, base_branch: "refs/heads/main"}));
                const draft = {
                  brief: {
                    title: "Service smoke Mission",
                    objective: "Implement a shared API and Client change.",
                    constraints: [],
                    acceptance_criteria: ["Both Projects pass the shared check."],
                    exploration_ids: []
                  },
                  projects,
                  leader_selection: null
                };
                const res = await tools.create_mission(draft);
                if (!res.staged || !res.requires_human_approval) throw new Error(JSON.stringify(res));
                return res;
                """
                res = mcp_rpc("tools/call", {"name": "sakti_codemode", "arguments": {"code": code}})
                assert res and "result" in res and not res["result"].get("isError"), res
            answer = "The Mission is ready for human review."
        elif "You are the Mission Leader in Specify." in text or "Mission Leader" in text:
            answer = 'Specify started with the approved brief. Which API response should the Client display?'
        else:
            answer = 'The requested shared feature is ready to scope into a Mission.'
        send({'jsonrpc': '2.0', 'method': 'session/update', 'params': {'sessionId': 'services-test', 'update': {'sessionUpdate': 'agent_message_chunk', 'content': {'type': 'text', 'text': answer}}}})
        if current.startswith("hold:"):
            # Wait on the Host pipe: SIGKILL closes it, ordinary cancellation reaps us.
            sys.stdin.read()
            break
        if current == "exit-after-chunk":
            sys.exit(7)
        result = {'stopReason': 'end_turn'}
    else:
        continue
    send({'jsonrpc': '2.0', 'id': ident, 'result': result})
