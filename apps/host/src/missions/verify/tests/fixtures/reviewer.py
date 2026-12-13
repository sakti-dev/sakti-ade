"""One deterministic, fresh, no-tools ACP peer per attempt. No external provider."""
import json
import os
import sys


def emit(**payload):
    print(json.dumps(dict(jsonrpc="2.0", **payload)), flush=True)


session = None
for line in sys.stdin:
    frame = json.loads(line)
    method, params = frame["method"], frame["params"]
    if method == "initialize":
        assert not params["clientCapabilities"]
        emit(id=frame["id"], result={"protocolVersion": 1})
    elif method == "session/new":
        assert session is None and not params["mcpServers"]
        assert params["cwd"] == os.getcwd() and not os.listdir(".")
        session = "isolated"
        emit(id=frame["id"], result={"sessionId": session})
    else:
        assert method == "session/prompt" and params["sessionId"] == session
        instructions = params["prompt"][0]["text"]
        assert "review" in instructions.lower() and "refs/heads/main" in instructions
        assert "integrated" in instructions and "acceptance" in instructions
        answer = '{"verdict":"passed","summary":"Acceptance criteria satisfied."}'
        for chunk in (answer[:20], answer[20:]):
            update = {"sessionUpdate": "agent_message_chunk",
                      "content": {"type": "text", "text": chunk}}
            emit(method="session/update", params={"sessionId": session, "update": update})
        emit(id=frame["id"], result={"stopReason": "end_turn"})
        break
