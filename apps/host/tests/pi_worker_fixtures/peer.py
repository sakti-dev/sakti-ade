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
assert args[args.index("--tools")+1] == "read,bash,edit,write"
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
if "--extension" in args:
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


model = dict(provider="fixture-provider", id="fixture")
session = str(uuid.uuid4())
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
            messageCount=len(history) if prompted else 0, pendingMessageCount=int(case == "queue"),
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
        system = dict(role="system", content="", toolsAdded=[dict(name=n) for n in
                      ("read", "bash", "edit", "write")])
        emit(type="message_start", message=system)
        emit(type="message_end", message=system)
        user = dict(role="user", content=[dict(type="text", text=cmd["message"])])
        emit(type="message_start", message=user)
        emit(type="message_end", message=user)
        msg = dict(role="assistant", model="fixture", provider="fixture-provider",
                   content=[], stopReason="pending")
        history = [system, user]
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
