"""Recording Pi peer for two Onboarding dispatches separated by Host restart."""

import json
import os
from pathlib import Path
import socket
import sys

model = {"provider": "fixture", "id": "onboarding", "name": "Onboarding Fixture"}
session_id = "fixture-onboarding-session"
if "--system-prompt" not in sys.argv:
    for line in sys.stdin:
        request = json.loads(line)
        assert request["type"] == "get_available_models"
        print(json.dumps({
            "type": "response", "id": request["id"], "command": request["type"],
            "success": True, "data": {"models": [model]},
        }), flush=True)
    sys.exit(0)

session = Path(sys.argv[sys.argv.index("--session") + 1])
instructions = Path(sys.argv[sys.argv.index("--system-prompt") + 1]).read_text()
assert "You are Sakti's Project Onboarding agent." in instructions
assert "--no-builtin-tools" in sys.argv and "--no-context-files" in sys.argv
assert Path.cwd().name.startswith("onboarding-pi-")
history = [json.loads(line) for line in session.read_text().splitlines()] if session.exists() else []
# Fault controls belong to this disposable peer only; never Host code or prompts.
case = Path(__file__).resolve().parent
mission = Path.cwd().name.removeprefix("onboarding-pi-")
def marked(kind):
    return (case / (kind + "-all")).exists() or (case / (kind + "-" + mission)).exists()


resumed = bool(history)
header = {"type": "session", "version": 3, "id": session_id, "cwd": str(Path.cwd())}
if resumed:
    assert history[0] == header
    assert history[-1]["message"]["content"][0]["text"] == "Read AGENTS.md and found the fixture project."
else:
    history.append(header)


def send(value):
    print(json.dumps(value), flush=True)


def call(method, params):
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as peer:
        peer.connect(os.environ["SAKTI_LIFECYCLE_SOCKET"])
        with peer.makefile("rwb", buffering=0) as stream:
            def transmit(**message):
                stream.write((json.dumps({"jsonrpc": "2.0", **message}) + "\n").encode())
            transmit(id=1, method="initialize", params={
                "protocolVersion": "2025-06-18", "capabilities": {},
                "clientInfo": {"name": "sakti-pi", "version": "1"},
            })
            assert "result" in json.loads(stream.readline())
            transmit(method="notifications/initialized")
            transmit(id=2, method=method, params=params)
            return json.loads(stream.readline())["result"]


for line in sys.stdin:
    request = json.loads(line)
    method = request["type"]
    result = {}
    if method == "get_available_models":
        result = {"models": [model]}
    elif method == "set_model":
        assert (request["provider"], request["modelId"]) == ("fixture", "onboarding")
    elif method == "get_state":
        if marked("before-offer"):
            # Process exits before the singleton bridge is armed or prompt is sent.
            sys.exit(6)
        if marked("require-login"):
            send({"type": "response", "id": request["id"], "command": method,
                  "success": False, "error": "authentication failed"})
            continue
        assert [tool["name"] for tool in call("tools/list", {})["tools"]] == ["sakti_codemode"]
        call("_sakti/ready", {"names": ["sakti_codemode"]})
        result = {
            "model": model, "sessionId": session_id, "pendingMessageCount": 0,
            "isStreaming": False, "isCompacting": False,
        }
    elif method == "prompt":
        message = request["message"]
        with (case / ("prompts-" + mission)).open("a") as log:
            log.write(json.dumps(message) + "\n")
        if resumed:
            assert message == "hi?"
        else:
            assert message.startswith("Start by investigating this checkout with sakti_codemode.")
            assert "You are Sakti" not in message
    else:
        assert method in ("set_auto_compaction", "set_auto_retry"), request
    send({"type": "response", "id": request["id"], "command": method, "success": True, "data": result})
    if method != "prompt":
        continue
    send({"type": "tool_execution_start", "toolName": "sakti_codemode"})
    output = call("tools/call", {
        "name": "sakti_codemode",
        "arguments": {"label": "Read project guidance", "code": "return await read({path:'AGENTS.md'});"},
    })
    assert output["structuredContent"]["status"] == "completed", output
    assert "Onboarding fixture instructions" in output["content"][0]["text"], output
    send({"type": "tool_execution_end", "toolName": "sakti_codemode"})
    if marked("hold-after-tool"):
        send({"type": "message_update", "assistantMessageEvent": {
            "type": "text_delta", "delta": "Partial after project read."}})
        # Test kills Host only after the HTTP transcript shows this partial.
        for _ in sys.stdin:
            pass
        sys.exit(0)
    text = "Hi! I still have the project guidance." if resumed else "Read AGENTS.md and found the fixture project."
    answer = {
        "role": "assistant", "provider": model["provider"], "model": model["id"],
        "stopReason": "stop", "content": [{"type": "text", "text": text}],
    }
    user = {"role": "user", "content": [{"type": "text", "text": message}]}
    for entry in (user, answer):
        parent = history[-1].get("id") if len(history) > 1 else None
        history.append({"type": "message", "id": f"{len(history):08x}", "parentId": parent, "message": entry})
    session.write_text("".join(json.dumps(item) + "\n" for item in history))
    send({"type": "message_end", "message": answer})
    send({"type": "agent_end"})
