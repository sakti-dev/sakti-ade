"""A real ACP stdio peer. No tools, network, Provider or Worker."""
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
                      agentInfo=dict(name="@mistralai/mistral-vibe", version="3.2.1"))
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
        send(method="session/update", params=dict(sessionId="work-slices", update=dict(
            sessionUpdate="agent_message_chunk", content=dict(type="text", text=answer))))
        result = dict(stopReason="end_turn")
    else:
        continue
    send(id=req["id"], result=result)
