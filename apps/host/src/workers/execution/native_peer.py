#!/usr/bin/env python3
"""Controlled protocol frames only. Never load a real account or run a tool."""
import json
import os
from pathlib import Path
import sys
import uuid

cwd = Path.cwd()
root = cwd.parents[3]
case = (root / "case").read_text()


def emit(**data):
    print(json.dumps(data), flush=True)


if len(sys.argv) == 2 and sys.argv[1] == "pi":
    sid = str(uuid.uuid4())
    file = None
    count = 0
    for line in sys.stdin:
        req = json.loads(line)
        command = req["type"]
        model = {"provider": "openai", "id": "selected"}
        if command == "set_auto_retry":
            assert req["enabled"] is True
            data = {}
        elif command == "set_auto_compaction":
            assert req["enabled"] is False
            data = {}
        elif command == "get_available_models":
            data = {"models": [model]}
        elif command == "get_state":
            data = dict(sessionId=sid, sessionFile=file, isCompacting=False,
                        isStreaming=bool(file and case == "busy"),
                        pendingMessageCount=0, messageCount=count, model=model,
                        autoCompactionEnabled=False, thinkingLevel="high")
        elif command == "switch_session":
            file = req["sessionPath"]
            path = Path(file)
            assert path == root / "worker-native" / cwd.name / "session"
            if not path.stat().st_size:
                sid = str(uuid.uuid4())
                header = dict(type="session", version=3, id=sid, cwd=str(cwd), timestamp="fixture")
                path.write_text(json.dumps(header) + "\n")
            rows = path.read_text().splitlines()
            sid = json.loads(rows[0])["id"]
            count = len(rows) - 1
            if case == "foreign":
                sid = str(uuid.uuid4())
            data = {"cancelled": case == "cancelled"}
        else:
            raise AssertionError(command)
        emit(id=req["id"], command=command, type="response", success=True, data=data)
    sys.exit(0)

here = next(p for p in Path(__file__).resolve().parents if p.parent.name == "versions")
agent = here.parent.parent.name
codex = agent == "codex"
vibe = agent == "mistral-vibe"
store = root / "worker-native" / cwd.name
if codex:
    assert sys.argv[1:] == ["app-server"]
    assert (Path(os.environ["CODEX_HOME"]) / "sessions").resolve() == store
elif vibe:
    config = (Path(os.environ["VIBE_HOME"]) / "config.toml").read_text()
    assert str(store) in config and "generate_titles = false" in config
else:
    assert sys.argv[1:] == ["acp", "--process-per-session", "--dangerously-skip-permissions"]
    assert (Path(os.environ["HOME"]) / ".gemini/antigravity-cli/conversations").resolve() == store

sid = (root / "prior").read_text() if case not in ("first", "missing") else None
mode = "default"
option = "thinking" if vibe else "thought_level"


def options():
    return [dict(id=k, category=k, type="select", currentValue=v,
                 options=[dict(value=x) for x in choices])
            for k, v, choices in [
                ("mode", mode, ["default", "auto-approve"]),
                ("model", "selected", ["selected"]),
                (option, "high", ["high"])]]


def save():
    if codex:
        path = store / "2026/01/01" / f"rollout-fixture-{sid}.jsonl"
        path.parent.mkdir(parents=True)
        path.write_text(json.dumps(dict(type="session_meta",
                        payload=dict(id=sid, cwd=str(cwd), model_provider="openai"))) + "\n" +
                        json.dumps(dict(type="future_telemetry", payload={"n": 1})) + "\n")
    elif vibe:
        path = store / f"session_fixture_{sid[:8]}"
        path.mkdir()
        (path / "meta.json").write_text(json.dumps(dict(session_id=sid, total_messages=2,
            environment=dict(working_directory=str(cwd)))))
        (path / "messages.jsonl").write_text('{"role":"user"}\n{"role":"assistant"}\n')
    else:
        (store / f"{sid}.pb").write_bytes(b"\x08\x01")


def update(kind, **props):
    emit(jsonrpc="2.0", method="session/update",
         params=dict(sessionId=sid, update=dict(sessionUpdate=kind, **props)))


for line in sys.stdin:
    req = json.loads(line)
    method = req["method"]
    p = req["params"]
    with (root / "trace").open("a") as trace:
        trace.write(method + "\n")
    if method == "initialized":
        continue
    if method == "initialize":
        if codex:
            result = dict(userAgent="codex/0.176.0 (fixture)", platformOs="linux", platformFamily="unix", codexHome=os.environ["CODEX_HOME"])
        else:
            info = (dict(name="@mistralai/mistral-vibe", version="3.2.1") if vibe
                    else dict(name="Antigravity ACP Server", version="1.5.29"))
            result = dict(protocolVersion=1, agentInfo=info, agentCapabilities=dict(
                loadSession=True, sessionCapabilities={"list": {}, "resume": {}}))
    elif method == "account/read":
        result = dict(account={"type": "apiKey"}, requiresOpenaiAuth=True)
    elif method == "model/list":
        result = dict(data=[dict(id="selected", hidden=False,
                                 supportedReasoningEfforts=[dict(reasoningEffort="high")])])
    elif codex and method == "thread/turns/list":
        assert p["threadId"] == sid and p["itemsView"] == "notLoaded"
        result = dict(data=[dict(id="accepted", status="completed", error=None)], nextCursor=None)
    elif method == "_auth/status":
        result = dict(authenticated=True, configError=None)
    elif method == "session/list":
        result = dict(sessions=[dict(sessionId=sid, cwd=str(cwd))] if sid else [])
    elif method in ("thread/start", "session/new", "session/load", "session/resume", "thread/resume"):
        fresh = method in ("thread/start", "session/new")
        assert p["cwd"] == str(cwd)
        if fresh:
            assert sid is None and (root / "create").exists()
            sid = str(uuid.uuid4())
            save()
        else:
            assert method == ("thread/resume" if codex else "session/load" if vibe else "session/resume")
            assert p["threadId" if codex else "sessionId"] == sid
            if case == "ambiguous":
                emit(jsonrpc="2.0", id=req["id"], error=dict(code=-32001, message="not found"))
                continue
        returned = str(uuid.uuid4()) if case == "foreign" else sid
        if codex:
            assert (p["ephemeral"] is False) if fresh else (p["excludeTurns"] and "ephemeral" not in p)
            assert p["approvalPolicy"] == "never" and p["sandbox"] == "danger-full-access"
            thread = dict(id=returned, modelProvider="openai", cwd=str(cwd), ephemeral=False,
                          path=str(next(store.rglob("*.jsonl"))),
                          status=dict(type="active" if case == "busy" else "idle"),
                          turns=[])
            result = dict(thread=thread, cwd=str(cwd), model="selected", reasoningEffort="high",
                          modelProvider="openai", approvalPolicy="never", approvalsReviewer="user",
                          sandbox=dict(type="dangerFullAccess"))
        else:
            if vibe and not fresh:
                update("user_message_chunk", content=dict(type="text", text="old user"))
                update("agent_message_chunk", content=dict(type="text", text="PRIVATE_REPLAY"))
            if case == "busy":
                update("tool_call", status="pending", toolCallId="work")
            result = dict(configOptions=options())
            if fresh or case == "foreign":
                result["sessionId"] = returned
    elif method == "session/set_config_option":
        assert vibe and p["configId"] == "mode" and p["value"] == "auto-approve"
        mode = p["value"]
        result = dict(configOptions=options())
    elif method in ("turn/start", "session/prompt"):
        assert (root / "dispatch").exists()
        assert p["threadId" if codex else "sessionId"] == sid
        prompt = p["input" if codex else "prompt"][0]["text"]
        assert ("CURRENT_ONLY" in prompt) == (case != "first")
        assert ("PRIOR_ONLY" in prompt) == (case == "missing")
        if case == "uncertain":
            sys.exit(1)
        if codex:
            if case == "restore":
                emit(method="account/rateLimits/updated", params=dict(rateLimits={}))
            emit(id=req["id"], result=dict(turn=dict(id="turn", status="inProgress")))
            emit(method="turn/completed", params=dict(threadId=sid,
                 turn=dict(id="turn", status="completed", error=None)))
            continue
        result = dict(stopReason="end_turn")
    else:
        raise AssertionError(method)
    emit(id=req["id"], result=result, **({} if codex else {"jsonrpc": "2.0"}))
