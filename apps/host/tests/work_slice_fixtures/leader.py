"""A real ACP stdio peer with a closed set of fixture responses."""
import json
import os
from pathlib import Path
import sys
import tomllib

home = Path(os.environ["VIBE_HOME"])
case = home.parent.parent
conf = tomllib.loads((home / "config.toml").read_text())
assert conf["disabled_tools"] == ["*"] and conf["enabled_tools"] == ["re:^$"]
assert not conf["enable_connectors"] and not conf["enable_mcp"]
assert json.loads(os.environ["VIBE_DISABLED_TOOLS"]) == ["*"]
assert os.environ["VIBE_ENABLE_CONNECTORS"] == os.environ["VIBE_ENABLE_MCP"] == "false"
model = "small"


def options():
    return [dict(id="model", type="select", category="model", currentValue=model,
                 options=[dict(value=k, name=k) for k in ["small", "large"]])]


def send(**msg):
    print(json.dumps(dict(jsonrpc="2.0", **msg)), flush=True)


for line in sys.stdin:
    req = json.loads(line)
    method = req.get("method")
    params = req.get("params", {})
    if method == "initialize":
        assert params["clientCapabilities"] == {}
        result = dict(protocolVersion=1,
                      agentInfo=dict(name="@mistralai/mistral-vibe", version="3.2.1"),
                      agentCapabilities={"_meta": {"saktiTools": 1, "saktiVerifySnapshot": 1}})
    elif method == "_auth/status":
        result = dict(authenticated=True, configError=None)
    elif method == "session/new":
        assert params == dict(cwd=os.getcwd(), mcpServers=[])
        result = dict(sessionId="work-slices", configOptions=options())
    elif method == "session/set_config_option":
        assert params["configId"] == "model"
        model = params["value"]
        result = dict(configOptions=options())
    elif method == "session/prompt":
        with (case / "events").open("a") as log:
            print(json.dumps(dict(req, pid=os.getpid(), cwd=os.getcwd(), model=model)), file=log)
        if (case / "hold-leader").exists():
            (case / "reached-leader").touch()
            sys.stdin.read()
            break
        answer = (case / "answer").read_text()
        access = params.get("_meta", {}).get("saktiTools")
        if access:
            auth = dict(sessionId="work-slices", binding=access["binding"])
            send(id="catalog", method=access["list"], params=auth)
            catalog = json.loads(sys.stdin.readline())["result"]["tools"]
            for tool in ("submit_work_slice_graph", "submit_worker_recovery_advice", "submit_review_verdict"):
                if any(entry["name"] == tool for entry in catalog):
                    try:
                        args = json.loads(answer)
                    except ValueError:
                        break
                    send(id="decision", method=access["call"], params=dict(auth, name=tool, arguments=args))
                    reply = json.loads(sys.stdin.readline())
                    assert reply["id"] == "decision"
                    break
        send(method="session/update", params=dict(sessionId="work-slices", update=dict(
            sessionUpdate="agent_message_chunk", content=dict(type="text", text=answer))))
        result = dict(stopReason="end_turn")
    else:
        continue
    send(id=req["id"], result=result)
