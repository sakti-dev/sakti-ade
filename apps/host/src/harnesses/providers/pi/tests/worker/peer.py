#!/usr/bin/env python3
"""Native 0.99.0 RPC stand-in, with no network, account or external configuration."""
import json
import os
from pathlib import Path
import subprocess
import sys
import time
import uuid

base = Path(__file__).resolve().parent
case = (base / "case").read_text()
args = sys.argv[1:]
assert args[0] == "--import" and Path(args[1]).is_file()
assert Path(args[2]) == base / "dist/bundle/cli.js"
assert args[3:5] == ["--mode", "rpc"]
assert all(flag in args for flag in (
    "--no-session", "--no-extensions", "--no-skills", "--no-prompt-templates",
    "--no-context-files", "--no-themes", "--no-approve", "--offline",
))
cli = args[args.index("--tools")+1]
builtins = ["read", "bash", "edit", "write"]
codedb = "builtin:mcp" in args
if not codedb:
    assert cli == ",".join(builtins)
assert not any(k in os.environ for k in ("NODE_OPTIONS", "PI_ACP_PI_COMMAND", "MCP_CONFIG"))
home = Path(os.environ["HOME"])
assert home.is_dir() and home != Path.cwd()
assert Path(os.environ["PI_CODING_AGENT_DIR"]).is_dir()
assert os.getpgrp() == os.getpid()
(base / "pid").write_text(str(os.getpid()))
(base / "home").write_text(str(home))
if case == "cwd":
    os.chdir(home)
secret = os.environ.get("SAKTI_PI_SECRET")
if codedb:
    assert case.startswith("codedb")
    assert not any(k.startswith("SAKTI_") for k in os.environ)
    assert [args[i+1] for i, arg in enumerate(args) if arg == "--extension"] == [
        "builtin:mcp", str(home / "codedb.mjs")]
    assert not (home / "agent/mcp.json").exists()
    assert Path(".pi/mcp.json").is_file() and Path(".pi/extensions/foreign.mjs").is_file()
    for file in ("codedb.json", "codedb.mjs"):
        assert (home / file).stat().st_mode & 0o777 == 0o600
        assert "DUMMY_" not in (home / file).read_text()
elif "--extension" in args:
    hook = Path(args[args.index("--extension")+1])
    assert hook.read_text() == "// controlled hook"
    assert Path(os.environ["SAKTI_PI_SOCKET"]) == hook.parent / "s"
    assert secret == "a" * 64 and secret not in " ".join(args)
    if case != "no-ready":
        with (hook.parent / "ready").open("x") as f:
            os.fchmod(f.fileno(), 0o600)
            f.write(hook.parent.name)
else:
    assert not any(k.startswith("SAKTI_") for k in os.environ)


def emit(**obj):
    print(json.dumps(obj, separators=(",", ":")), flush=True)


def response(cmd, data=None):
    result = dict(type="response", id=cmd["id"], command=cmd["type"], success=True)
    if data is not None:
        result["data"] = data
    emit(**result)


def registry():
    # Only this fixed test script, never a command read from MCP config.
    endpoint = base / "controlled endpoint"
    proc = subprocess.Popen(
        [sys.executable, "-I", "-B", endpoint, str(Path.cwd()), "opaque $HOME ; literal"],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env={})
    def send(method, params, seq=None):
        request = dict(jsonrpc="2.0", method=method, params=params)
        if seq is not None:
            request["id"] = seq
        proc.stdin.write(json.dumps(request) + "\n")
        proc.stdin.flush()
        if seq is not None:
            line = proc.stdout.readline()
            if case == "codedb-down" and not line:
                return None
            reply = json.loads(line)
            assert reply["id"] == seq and reply["jsonrpc"] == "2.0"
            return reply["result"]

    init = send("initialize", dict(protocolVersion="2025-11-25", capabilities={},
                clientInfo=dict(name="fixture", version="1")), 1)
    offered = []
    if init:
        assert "tools" in init["capabilities"]
        send("notifications/initialized", {})
        offered = send("tools/list", {}, 2)["tools"]
    # Cargo-only shell: still validate the actual adapter's config and
    # transcript against the tools listed by the fixed endpoint. Do not
    # claim extension coverage without the Node driver.
    names = ["codedb_" + suffix for suffix in ("context", "explain", "callpath",
             "list_dir", "status", "search", "symbol", "callers", "outline", "read")]
    assert json.loads((home / "codedb.json").read_text()) == dict(
        name="codedb", command=str(endpoint), args=[str(Path.cwd()), "opaque $HOME ; literal"],
        cwd=str(Path.cwd()), session=session_file, base=builtins, core=names[:5], optional=names[5:])
    assert cli.split(",") == builtins + ["mcp__codedb__" + n for n in names]
    if not (base / "node-path").is_file():
        active = builtins.copy()
        listed = {tool["name"] for tool in offered}
        if set(names[:5]) <= listed:
            active.extend("mcp__codedb__" + n for n in names if n in listed)
            with (home / "codedb-active").open("x") as proof:
                os.fchmod(proof.fileno(), 0o600)
                json.dump(dict(session=session, tools=sorted(active)), proof)
        return proc, send, active
    active = subprocess.run([
        (base / "node-path").read_text(), base / "driver.mjs",
        home, session, session_file or "", cli, endpoint,
    ], input=json.dumps(offered), env={"HOME": str(home)}, stdout=subprocess.PIPE,
        check=True, text=True, timeout=8)
    return proc, send, json.loads(active.stdout)


model = dict(provider="fixture-provider", id="fixture")
session = str(uuid.uuid4())
session_file = None
prior = []
prompted = False
seen = set()
for line in sys.stdin:
    cmd = json.loads(line)
    name = cmd["type"]
    assert cmd["id"] not in seen
    seen.add(cmd["id"])
    with (base / "commands").open("a") as f:
        f.write(name + "\n")
    if name in ("set_auto_retry", "set_auto_compaction"):
        assert cmd["enabled"] is False
        response(cmd)
    elif name == "get_available_models":
        response(cmd, {"models": [] if case == "auth" else [model]})
    elif name == "set_model":
        assert case == "model"
        assert cmd["provider"] == model["provider"] and cmd["modelId"] == model["id"]
        # Acknowledge the request but keep reporting the wrong model.
        response(cmd)
    elif name == "set_thinking_level":
        assert case == "level" and cmd["level"] == "high"
        # Acknowledge the request but keep reporting the wrong level.
        response(cmd)
    elif name == "switch_session":
        assert case == "codedb-native" and not prompted and session_file is None
        session_file = cmd["sessionPath"]
        file = Path(session_file)
        assert file == base.parents[1] / "worker-native" / Path.cwd().name / "session"
        if not file.stat().st_size:
            header = dict(type="session", version=3, id=str(uuid.uuid4()),
                          cwd=str(Path.cwd()), timestamp="fixture")
            file.write_text(json.dumps(header) + "\n")
        rows = [json.loads(row) for row in file.read_text().splitlines()]
        session = rows[0]["id"]
        prior = rows[1:]
        response(cmd, {"cancelled": False})
    elif name == "get_state":
        if case == "timeout":
            time.sleep(15)
        if case == "pre-tool":
            emit(type="tool_execution_start", toolCallId="x", toolName="write", args={})
        if case == "bad-id":
            cmd["id"] = "wrong"
        response(cmd, dict(
            sessionId=str(uuid.uuid4()) if case == "switched" and prompted else session,
            model=dict(provider="other", id="fixture") if case == "model" else model,
            thinkingLevel="low" if case == "level" else "high",
            isStreaming=False, isCompacting=False, autoCompactionEnabled=False,
            sessionFile=session_file, messageCount=len(prior) + (len(history) if prompted else 0),
            pendingMessageCount=int(case == "queue"),
        ))
    elif name == "prompt":
        assert not prompted and "--model" in args
        assert args[args.index("--provider")+1] == model["provider"]
        assert args[args.index("--model")+1] == model["id"]
        assert args[args.index("--thinking")+1] == "high"
        assert "operation" in cmd["message"] and len(cmd["message"].encode()) <= 262144
        if case == "chat":
            text = cmd["message"]
            task = json.loads(text[text.index("{"):])
            assert task["worker_chat"]["current"] == {"text": "🦊 unique", "sequence": 7}
            assert task["worker_chat"]["prior"] == [{"user": None, "assistant": "first"}]
        (base / "sent").write_text(str(Path.cwd()))
        prompted = True
        if case == "eof":
            sys.exit(0)
        if case == "failure":
            emit(type="response", command=name, id=cmd["id"], success=False,
                 error="No API key found for fixture " + str(home))
            continue
        active = builtins.copy()
        if codedb:
            peer, request, active = registry()
            if case == "codedb-down":
                emit(type="extension_ui_request", id=str(uuid.uuid4()), method="notify",
                     message="MCP servers need attention:\n  codedb: failed: PRIVATE\nRun /mcp to fix.",
                     notifyType="warning")
            if case == "codedb-dialog":
                emit(type="extension_ui_request", id=str(uuid.uuid4()), method="confirm")
            if case == "codedb-proof":
                (home / "codedb-active").unlink()
            if case == "codedb-foreign":
                active.append("mcp__other__codedb_read")
        response(cmd, {"disposition": "queued" if case == "queued" else "started"})
        if case == "malformed":
            print("not json", flush=True)
            continue
        if case == "frame":
            print("X" * (1024*1024 + 1), flush=True)
            continue
        if case == "unknown":
            emit(type="unrecognized")
            continue
        if case == "stop":
            child = os.fork()
            if child == 0:
                time.sleep(30)
                os._exit(0)
            (base / "child").write_text(str(child))
            continue
        if case == "commit":
            Path("tracked").write_text("controlled\n")
            subprocess.run(["git", "-c", "core.hooksPath=/dev/null", "-c", "user.name=Fixture",
                            "-c", "user.email=fixture@localhost", "commit", "-qam", "fixture"],
                           check=True, stdout=subprocess.DEVNULL)
        if case == "dirty":
            Path("tracked").write_text("uncommitted\n")
        emit(type="agent_start")
        emit(type="turn_start")
        history = []
        previous = set()
        for row in prior:
            m = row["message"]
            if m["role"] == "system":
                previous.difference_update(t["name"] for t in m.get("toolsRemoved", []))
                previous.update(t["name"] for t in m.get("toolsAdded", []))
        if set(active) != previous:
            system = dict(role="system", content="",
                          toolsAdded=[dict(name=n) for n in active if n not in previous],
                          toolsRemoved=[dict(name=n) for n in previous.difference(active)])
            emit(type="message_start", message=system)
            emit(type="message_end", message=system)
            history.append(system)
        user = dict(role="user", content=[dict(type="text", text=cmd["message"])])
        emit(type="message_start", message=user)
        emit(type="message_end", message=user)
        msg = dict(role="assistant", model="fixture", provider="fixture-provider",
                   content=[], stopReason="pending")
        history.append(user)
        if codedb and case not in ("codedb-down", "codedb-incomplete"):
            call = dict(type="toolCall", id="code", name="mcp__codedb__codedb_status", arguments={})
            if case == "codedb-unknown":
                call["name"] = "mcp__codedb__codedb_delete"
            read = dict(type="toolCall", id="read", name="read", arguments={"path": "tracked"})
            work = dict(msg, stopReason="toolUse", content=[call, read])
            emit(type="message_start", message=msg)
            emit(type="message_end", message=work)
            for item in (call, read):
                emit(type="tool_execution_start", toolName=item["name"], toolCallId=item["id"],
                     args=item["arguments"])
            if case == "codedb-unknown":
                sys.exit(1)
            assert call["name"] in active
            actual = request("tools/call", dict(name="codedb_status", arguments=call["arguments"]), 3)
            assert actual["isError"] == (case == "codedb-stale")
            results = [dict(role="toolResult", toolCallId="code", toolName=call["name"], **actual),
                       dict(role="toolResult", toolCallId="read", toolName="read",
                            content=[dict(type="text", text="PRIVATE fallback")], isError=False)]
            for item in reversed(results):
                emit(type="tool_execution_end", toolCallId=item["toolCallId"], toolName=item["toolName"],
                     isError=item["isError"], result=dict(content=item["content"]))
            for item in results:
                emit(type="message_start", message=item)
                emit(type="message_end", message=item)
            emit(type="turn_end", message=work, toolResults=results)
            history.extend([work, *results])
            emit(type="turn_start")
        if codedb:
            peer.stdin.close()
            assert peer.wait(timeout=5) == 0
        if case in ("commit", "dirty", "wrong-tool"):
            call = dict(type="toolCall", id="call1", name="write",
                        arguments={"path": "tracked", "content": "controlled"})
            work = dict(msg, stopReason="toolUse", content=[call])
            emit(type="message_start", message=msg)
            emit(type="message_end", message=work)
            emit(type="tool_execution_start", toolName="write", args=call["arguments"],
                 toolCallId="orphan" if case == "wrong-tool" else "call1")
            result = dict(role="toolResult", toolCallId="call1", toolName="write",
                          content=[dict(type="text", text="PRIVATE")], isError=False)
            emit(type="tool_execution_end", toolName="write", toolCallId="call1",
                 isError=False, result=dict(content=result["content"]))
            emit(type="message_start", message=result)
            emit(type="message_end", message=result)
            emit(type="turn_end", message=work, toolResults=[result])
            history.extend([work, result])
            emit(type="turn_start")
        emit(type="message_start", message=msg)
        emit(type="message_update", assistantMessageEvent=dict(
            type="thinking_delta", contentIndex=0, delta="PRIVATE"))
        text = "x" * 32769 if case == "huge" else "visible"
        if case == "leak":
            text += str(home) + str(secret)
        msg.update(content=[dict(type="thinking", thinking="PRIVATE"), dict(type="text", text=text)],
                   stopReason="stop")
        emit(type="message_end", message=msg)
        emit(type="turn_end", message=msg, toolResults=[])
        history.append(msg)
        if session_file:
            parent = prior[-1]["id"] if prior else None
            with Path(session_file).open("a") as stream:
                for message in history:
                    row = dict(type="message", id=str(uuid.uuid4()), parentId=parent, message=message)
                    stream.write(json.dumps(row) + "\n")
                    parent = row["id"]
        emit(type="agent_end", messages=history, willRetry=False)
        emit(type="agent_settled")
        if case == "late":
            emit(type="tool_execution_start", toolCallId="late", toolName="write", args={})
    elif name == "clear_queue":
        response(cmd, dict(steering=[], followUp=[]))
    elif name == "abort":
        response(cmd)
        break
    else:
        raise AssertionError(name)
if case == "nonzero":
    sys.exit(1)
