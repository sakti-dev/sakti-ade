#!/usr/bin/env python3
"""Offline review transport peers. No native provider, login or external service."""
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile

READ = "read_review_file"
PROJECT = "33333333-3333-4333-8333-333333333333"
ARGS = {"project_id": PROJECT, "path": "docs/check.txt"}
DENIED = ["propose_mission_references", "create_mission", "request_build_approval",
          "complete_task", "message_leader", "update_todos", "message_worker",
          "manage_work_slice", "orchestration_status", "get_verify_findings", "manage_script",
          "propose_repair_slices", "explore", "delegate_subagent", "list_missions", "get_mission",
          "tool_search", "tool_call", "read", "bash", "tools/list"]


def emit(**fields):
    print(json.dumps(dict(jsonrpc="2.0", **fields)), flush=True)


def rpc(method, params, error=None):
    emit(id="test", method=method, params=params)
    result = json.loads(sys.stdin.readline())
    assert result["id"] == "test"
    if error is not None:
        assert result["error"]["code"] == error, result
    else:
        return result["result"]


def acp(params, mode):
    assert os.environ["VIBE_ENABLE_MCP"] == "false"
    assert os.environ["VIBE_DISABLED_TOOLS"] == '["*"]'
    assert os.environ["VIBE_ENABLED_TOOLS"] == '["re:^$"]'
    assert "SAKTI_LIFECYCLE_SOCKET" not in os.environ
    if mode == "legacy":
        assert "_meta" not in params
        rpc("_sakti/tools/list", {}, -32601)
        return
    access = params["_meta"]["saktiTools"]
    auth = {"binding": access["binding"], "sessionId": params["sessionId"]}
    tool, = rpc(access["list"], auth)["tools"]
    assert tool["name"] == READ and not tool["inputSchema"]["additionalProperties"]
    assert set(tool["inputSchema"]["required"]) == {"project_id", "path"}

    def call(tool_name, args, error=None, **extra):
        return rpc(access["call"], {**auth, "name": tool_name, "arguments": args, **extra}, error)

    call(READ, ARGS, -32602, binding="wrong")
    call(READ, ARGS, -32602, sessionId="another")
    for name in DENIED:
        args = {"name": READ, "arguments": ARGS} if name == "tool_call" else {}
        call(name, args, -32602)
    if mode == "malformed":
        for bad in (dict(ARGS, commit="f" * 40), dict(ARGS, path="../other"), dict(ARGS, root="/")):
            call(READ, bad, -32602)
    elif mode == "stale":
        call(READ, ARGS, -32602)
    else:
        assert call(READ, ARGS) == {"text": f"{PROJECT}/docs/check.txt: frozen"}
        assert call(READ, dict(ARGS, path="missing.txt")) == {"error": "file_unavailable"}


def mcp(method, params):
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
        sock.settimeout(5)
        sock.connect(os.environ["SAKTI_LIFECYCLE_SOCKET"])
        with sock.makefile("rb") as stream:
            def send(**fields):
                sock.sendall((json.dumps(dict(jsonrpc="2.0", **fields)) + "\n").encode())
            send(id=1, method="initialize", params={"protocolVersion": "2025-06-18"})
            assert json.loads(stream.readline())["id"] == 1
            send(method="notifications/initialized", params={})
            send(id=2, method=method, params=params)
            line = stream.readline()
            return json.loads(line) if line else {}


def activate(mode, base):
    assert not any(key in os.environ for key in ("SAKTI_PI_PLAN_SESSION", "SAKTI_LIFECYCLE"))
    assert json.loads(os.environ["SAKTI_PI_REVIEW_SCHEMA"])[0]["name"] == READ
    assert not mcp("tools/list", {})
    assert not mcp("_sakti/ready", {"names": [READ, "bash"]})
    if mode == "scoped":
        # Exercise the actual shipped extension when Node is on PATH. The
        # Python-only peer still proves the Host protocol on minimal dev shells.
        child = None
        if (base / "driver-node").exists():
            child = subprocess.Popen([base / "driver-node", base / "driver.mjs"],
                                     stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
            assert child.stdout.readline() == "ready\n"
        else:
            assert mcp("_sakti/ready", {"names": [READ]})["result"] == {}
        # Exact activation alone must not authorize reads before dispatch.
        assert "error" in mcp("tools/call", {"name": READ, "arguments": ARGS})
        return child


def pi(params, mode, child):
    assert "_meta" not in params
    if mode == "unconfirmed":
        assert len(params["prompt"]) == 3
        return
    assert READ in params["prompt"][-1]["text"]
    assert not mcp("tools/list", {})
    for name in DENIED:
        assert "error" in mcp("tools/call", {"name": name, "arguments": {}})
    if child:
        reply, _ = child.communicate(json.dumps(ARGS) + "\n", timeout=5)
        assert child.returncode == 0
        result = json.loads(reply)["details"]
    else:
        answer = mcp("tools/call", {"name": READ, "arguments": ARGS})["result"]
        assert not answer["isError"]
        result = answer["structuredContent"]
    assert result == {"text": f"{PROJECT}/docs/check.txt: frozen"}


def peer():
    base = Path(__file__).parent
    mode = (base / "mode").read_text()
    for line in sys.stdin:
        request = json.loads(line)
        method, params = request["method"], request["params"]
        if method == "initialize":
            assert params["clientCapabilities"] == {}
            info = {"name": "@mistralai/mistral-vibe", "version": "3.2.1"}
            caps = {"saktiTools": 1}
            if mode != "legacy":
                caps["saktiVerifySnapshot"] = 1
            result = {"protocolVersion": 1, "agentInfo": info, "agentCapabilities": {"_meta": caps}}
        elif method == "_auth/status":
            result = {"authenticated": True, "configError": None}
        elif method == "session/new":
            assert params == {"cwd": os.getcwd(), "mcpServers": []}
            assert not os.listdir(".")
            rpc("_sakti/tools/call", {"name": READ, "arguments": ARGS}, -32601)
            result = {"sessionId": "fresh"}
        elif method == "session/prompt":
            assert params["sessionId"] == "fresh"
            for name in ["fs/read_text_file", "fs/write_text_file", "terminal/create",
                         "tools/list", "tools/call"]:
                rpc(name, {}, -32601)
            assert rpc("session/request_permission", {})["outcome"]["outcome"] == "cancelled"
            acp(params, mode)
            emit(method="session/update", params={"sessionId": "fresh", "update": {
                "sessionUpdate": "agent_message_chunk",
                "content": {"type": "text", "text": "peer-checked"}}})
            result = {"stopReason": "end_turn"}
        else:
            raise AssertionError(method)
        emit(id=request["id"], result=result)


def native():
    base = Path(__file__).parent
    mode = (base / "mode").read_text()
    assert "--mode" in sys.argv and "rpc" in sys.argv
    if mode == "cancel":
        assert "--no-tools" in sys.argv
        child = None
    else:
        assert "--no-builtin-tools" in sys.argv
        child = activate(mode, base)
    for line in sys.stdin:
        request = json.loads(line)
        command = request["type"]
        result = None
        if command == "get_available_models":
            result = {"models":[{"provider":"fixture", "id":"model"}]}
        elif command == "get_state":
            result = {"sessionId":"fresh", "model":{"provider":"fixture", "id":"model"},
                      "isStreaming":False, "isCompacting":False, "pendingMessageCount":0}
        elif command == "prompt":
            result = {"disposition":"started"}
            if mode == "scoped":
                pi({"prompt":[{"text":request["message"]}]}, mode, child)
            else:
                assert READ not in request["message"]
        else:
            assert command in ("set_auto_compaction", "set_auto_retry")
        print(json.dumps({"type":"response", "id":request["id"], "command":command,
                          "success":True, "data":result}), flush=True)
        if command == "prompt":
            if mode == "cancel":
                descendant = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(60)"])
                (base / "child").write_text(str(descendant.pid))
                descendant.wait()
                return
            print(json.dumps({"type":"message_end", "message":{"role":"assistant",
                              "provider":"fixture", "model":"model", "stopReason":"stop",
                              "content":[{"type":"text","text":"peer-checked"}]}}), flush=True)
            print('{"type":"agent_settled"}', flush=True)


def launch():
    with tempfile.TemporaryDirectory(prefix="review-grant-") as name:
        root = Path(name).resolve()
        if real_node := shutil.which("node"):
            (root / "driver-node").symlink_to(Path(real_node).resolve())
            shutil.copyfile(Path(__file__).with_suffix(".mjs"), root / "driver.mjs")
        script = Path(__file__).read_text().split("\n", 1)[1]
        (root / "pi").write_text("#!" + sys.executable + "\n" + script)
        (root / "pi").chmod(0o700)
        env = dict(PATH=os.environ["PATH"], HOME=str(root), PI_CODING_AGENT_DIR=str(root / "profile"),
                   SAKTI_SNAPSHOT_PEER=str(root), SAKTI_PI_BIN=str(root / "pi"))
        subprocess.run([sys.argv[2], "--ignored", "--exact", "snapshot_pi_child"],
                       env=env, cwd=root, timeout=60, check=True)
        assert (root / "verified").is_file()


if Path(__file__).name == "pi":
    native()
elif sys.argv[1:] and sys.argv[1] == "launch":
    launch()
else:
    peer()
