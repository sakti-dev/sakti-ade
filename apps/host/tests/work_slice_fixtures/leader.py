"""A real ACP stdio peer with a closed set of fixture responses."""
import json
import os
from pathlib import Path
import socket
import sys
import tomllib
import traceback

home = Path(os.environ["VIBE_HOME"])
case = home.parent.parent
def record_failure(kind, error, frames):
    with (case / "leader-error").open("a") as log:
        traceback.print_exception(kind, error, frames, file=log)
    sys.__excepthook__(kind, error, frames)

sys.excepthook = record_failure
conf = tomllib.loads((home / "config.toml").read_text())
assert conf["disabled_tools"] == ["*"] and conf["enabled_tools"] == ["re:^$"]
assert not conf["enable_connectors"] and not conf["enable_mcp"]
assert json.loads(os.environ["VIBE_DISABLED_TOOLS"]) == ["*"]
assert os.environ["VIBE_ENABLE_CONNECTORS"] == os.environ["VIBE_ENABLE_MCP"] == "false"
model = "small"
codemode = os.environ.get("SAKTI_VIBE_CODEMODE_ONLY") == "1"


def options():
    return [dict(id="model", type="select", category="model", currentValue=model,
                 options=[dict(value=k, name=k) for k in ["small", "large"]])]


def send(**msg):
    print(json.dumps(dict(jsonrpc="2.0", **msg)), flush=True)


def mcp(method, params):
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as peer:
        peer.connect(str(Path(os.environ["PYTHONPATH"]) / "mcp"))
        with peer.makefile("rwb", buffering=0) as stream:
            def send_frame(**frame):
                stream.write((json.dumps(dict(jsonrpc="2.0", **frame)) + "\n").encode())
            send_frame(id=1, method="initialize", params={"protocolVersion": "2025-06-18"})
            assert "result" in json.loads(stream.readline())
            send_frame(method="notifications/initialized")
            send_frame(id=2, method=method, params=params)
            return json.loads(stream.readline())["result"]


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
        if codemode:
            mcp("_sakti/ready", {"names": ["sakti_codemode"]})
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
        if codemode:
            prompt = params["prompt"][0]["text"]
            if "verify.submit_verdict" in prompt:
                script = """const evidence = await read({project:"33333333-3333-4333-8333-333333333333",path:"source.txt"});
                    if (evidence.content !== "API") throw Error("Unexpected pinned evidence");
                    return await verify.submit_verdict(""" + answer + ");"
            elif "assessment.submit_worker_recovery_advice" in prompt:
                script = "return await assessment.submit_worker_recovery_advice(" + answer + ");"
            elif "orchestration.launch" in prompt and (case / "orchestration-launch.js").exists():
                script = (case / "orchestration-launch.js").read_text()
            elif "orchestration.launch" in prompt:
                try:
                    graph = json.loads(answer)
                except ValueError:
                    graph = None
                script = None if not graph else (
                    "return await orchestration.launch(" + json.dumps(
                        dict(mode="dag", slices=graph["slices"])
                    ) + ");"
                )
            elif (case / "leader-script.js").exists():
                script = (case / "leader-script.js").read_text()
            else:
                script = None
            if script:
                reply = mcp("tools/call", {"name": "sakti_codemode", "arguments": {"code": script}})
                assert not reply.get("isError"), reply
                if reply["structuredContent"]["status"] != "completed":
                    with (case / "script-error").open("a") as log:
                        print(reply["content"], file=log)
        send(method="session/update", params=dict(sessionId="work-slices", update=dict(
            sessionUpdate="agent_message_chunk", content=dict(type="text", text=answer))))
        result = dict(stopReason="end_turn")
    else:
        continue
    send(id=req["id"], result=result)
