#!/usr/bin/env python3
"""Deterministic ACP peer for the assembled services smoke test, without credentials."""
import json
import sys
import os
import time
from pathlib import Path
import tomllib

home = Path(os.environ["VIBE_HOME"])
root = home.parent.parent
config = tomllib.loads((home / "config.toml").read_text())
assert config["enabled_tools"] == ["re:^$"] and config["disabled_tools"] == ["*"]
assert not config["enable_connectors"] and not config["enable_mcp"]
assert json.loads(os.environ["VIBE_ENABLED_TOOLS"]) == ["re:^$"]
assert json.loads(os.environ["VIBE_DISABLED_TOOLS"]) == ["*"]
assert os.environ["VIBE_ENABLE_CONNECTORS"] == os.environ["VIBE_ENABLE_MCP"] == "false"
settings = {"model": "small", "reasoning_effort": "low"}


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
        result = {"sessionId": "services-test", "configOptions": options()}
    elif method == "session/set_config_option":
        if not (root / "ignore-options").exists():
            settings[request["params"]["configId"]] = request["params"]["value"]
        result = {"configOptions": options()}
    elif method == 'session/prompt':
        text = '\n'.join(block.get('text', '') for block in request['params']['prompt'])
        current = json.loads(request["params"]["prompt"][-1]["text"].split(": ", 1)[1])
        if current.startswith("hold:"):
            answer = "Partial " + current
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
                access = request["params"]["_meta"]["saktiTools"]
                send({"jsonrpc": "2.0", "id": "draft", "method": access["call"], "params": {
                    "sessionId": "services-test", "binding": access["binding"], "name": "propose_specification",
                    "arguments": {"markdown": "Superseded Leader draft.", "projects": []},
                }})
                reply = json.loads(sys.stdin.readline())
                assert reply["id"] == "draft"
        elif current in ("Implement the shared API and desktop feature with a shared acceptance check.",
                         "Implement the shared change in API and Desktop"):
            access = request["params"]["_meta"]["saktiTools"]
            scope = {"sessionId": "services-test", "binding": access["binding"]}
            send({"jsonrpc":"2.0","id":"projects","method":access["list"],"params":scope})
            projects = json.loads(sys.stdin.readline())["result"]["projects"]
            selected = [{"project_id": project["project_id"], "base_branch": "refs/heads/main"}
                        for project in projects]
            draft = {"brief": {"title": "Service smoke Mission", "objective": "Implement a shared API and Client change.",
                               "constraints": [], "acceptance_criteria": ["Both Projects pass the shared check."],
                               "exploration_ids": []}, "projects": selected, "leader_selection": None}
            send({"jsonrpc":"2.0","id":"proposal","method":access["call"],
                  "params":dict(scope, name="create_mission", arguments=draft)})
            assert json.loads(sys.stdin.readline())["result"]["requiresHumanApproval"]
            answer = "The Mission is ready for human review."
        elif "You are the Mission Leader in Specify." in text:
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
