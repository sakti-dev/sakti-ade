"""Scripted provider RPC for a background Explore child.

The Host owns the real process, helper, grant, database and Worker projection.
The test writes "script" (the Captain Code Mode body) and "child-report" (the
Explore child's final message) before each turn. The child writes
"reached-child" and then waits while "hold-child" exists, so a follow-up
Captain turn can be observed while the child is still running.
"""
import json, os, socket, sys, time, uuid
from pathlib import Path

base = Path(__file__).resolve().parent
model = {"provider": "local", "id": "a", "name": "A"}
child = Path.cwd().name.startswith("subagent-")


def send(obj):
    print(json.dumps(obj), flush=True)


def bridge(method, params):
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as conn:
        conn.connect(os.environ["SAKTI_LIFECYCLE_SOCKET"])
        with conn.makefile("rwb", buffering=0) as io:
            def tx(**fields):
                io.write((json.dumps(dict(jsonrpc="2.0", **fields)) + "\n").encode())
            tx(id=1, method="initialize", params={"protocolVersion": "2025-06-18",
               "capabilities": {}, "clientInfo": {"name": "fixture", "version": "1"}})
            assert "result" in json.loads(io.readline())
            tx(method="notifications/initialized")
            tx(id=2, method=method, params=params)
            return json.loads(io.readline())["result"]


if "--version" in sys.argv:
    print("0.99.0")
    sys.exit(0)
if "--system-prompt" in sys.argv:
    assert child or Path.cwd().name == "plan-cwd"
    assert "--no-builtin-tools" in sys.argv and "--no-context-files" in sys.argv
    session = Path(sys.argv[sys.argv.index("--session") + 1])
    restored = []
    if session.exists() and session.read_text().strip():
        restored = [json.loads(line) for line in session.read_text().splitlines()]
    sid = restored[0]["id"] if restored else str(uuid.uuid4())
    history = restored or [
        {"type": "session", "version": 3, "id": sid, "cwd": str(Path.cwd())}
    ]

for line in sys.stdin:
    r = json.loads(line)
    method = r["type"]
    data = {}
    if method == "get_available_models":
        data = {"models": [model]}
    elif method == "set_auto_retry":
        assert r["enabled"] is True
    elif method == "set_auto_compaction":
        assert r["enabled"] is True
    elif method == "set_model":
        assert r["modelId"] == "a"
    elif method == "get_state":
        assert [t["name"] for t in bridge("tools/list", {})["tools"]] == ["sakti_codemode"]
        bridge("_sakti/ready", {"names": ["sakti_codemode"]})
        data = {"model": model, "sessionId": sid, "sessionFile": str(session),
                "pendingMessageCount": 0, "isStreaming": False, "isCompacting": False,
                "autoCompactionEnabled": True}
    elif method == "get_session_stats":
        data = {"sessionId": sid}
    elif method == "prompt":
        data = {"disposition": "started"}
    elif method == "abort":
        sys.exit(0)
    else:
        raise AssertionError(r)
    send({"type": "response", "id": r["id"], "command": method, "success": True, "data": data})
    if method != "prompt":
        continue
    if child:
        with (base / "offered").open("a") as f:
            print(json.dumps([Path.cwd().name, r["message"]]), file=f)
        assert "compare the evidence" in r["message"]
        # Stay running until the test releases the hold, so the follow-up
        # Captain turn is observed against a live child rather than a replay.
        (base / "reached-child").write_text("")
        deadline = time.time() + 30
        while (base / "hold-child").exists() and time.time() < deadline:
            time.sleep(0.05)
        report = (base / "child-report").read_text()
        ans = {"role": "assistant", "provider": "local", "model": "a",
               "stopReason": "stop", "content": [{"type": "text", "text": report}]}
    else:
        script = (base / "script").read_text()
        send({"type": "tool_execution_start", "toolName": "sakti_codemode"})
        result = bridge("tools/call", {"name": "sakti_codemode",
                        "arguments": {"label": "Background Explore", "code": script}})
        send({"type": "tool_execution_end", "toolName": "sakti_codemode"})
        status = result.get("structuredContent", {}).get("status")
        text = result["content"][0]["text"]
        with (base / "script-results").open("a") as f:
            print(json.dumps({"status": status, "text": text}), file=f)
        # A rejected script is reported through the tool result, never hidden by
        # a friendly assistant sentence.
        reply = "turn delivered" if status == "completed" else text
        ans = {"role": "assistant", "provider": "local", "model": "a",
               "stopReason": "stop", "content": [{"type": "text", "text": reply}]}
    for msg in ({"role": "user", "content": [{"type": "text", "text": r["message"]}]}, ans):
        history.append({"type": "message", "id": f"{len(history):08x}",
                        "parentId": history[-1].get("id"), "message": msg})
    session.write_text("".join(json.dumps(m) + "\n" for m in history))
    send({"type": "message_end", "message": ans})
    send({"type": "agent_end"})
    send({"type": "agent_settled"})
