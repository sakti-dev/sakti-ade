#!/usr/bin/env python3
"""Disposable, deliberately strict native and ACP peers. Never call a real runtime."""
import json
import os
from pathlib import Path
import sys
import time

here = next(p for p in Path(__file__).resolve().parents if p.parent.name == "versions")
case = (here / "case").read_text()
native = here.parent.parent.name == "codex"
home = Path(os.environ["HOME"])
assert home.is_relative_to(here.parent.parent) and home != Path.cwd()
assert not any(k.startswith(("SAKTI_", "NODE_", "AGY_ACP_")) for k in os.environ)
assert os.getpgrp() == os.getpid()
(here / "pid").write_text(str(os.getpid()))
if native:
    assert sys.argv[1:] == ["app-server"] and Path(sys.argv[0]).name == "codex"
    assert Path(os.environ["CODEX_HOME"]) == home / ".codex"
else:
    assert sys.argv[1:] == ["acp", "--process-per-session", "--dangerously-skip-permissions"]
    assert os.environ["AGY_CLI_DISABLE_AUTO_UPDATE"] == "true"


def record(name):
    with (here / "calls").open("a") as f:
        f.write(name + "\n")


def send(**v):
    if not native:
        v["jsonrpc"] = "2.0"
    print(json.dumps(v), flush=True)


def options():
    data = [dict(id=k, category=k, type="select", currentValue=v,
                 options=[dict(value=a, name=a) for a in vs]) for k, v, vs in [
        ("mode", "plan" if case == "narrow" else "default", ["default", "plan"]),
        ("model", model, ["initial", "selected"]),
        ("thought_level", effort, ["low", "high"])]]
    if case == "missing_policy":
        return data[1:]
    if case == "unoffered":
        data[1]["options"] = [dict(value="initial", name="initial")]
    if case == "unoffered_level":
        data[2]["options"] = [dict(value="low", name="low")]
    return data + [data[0]] if case == "duplicate_mode" else data


def permission(number):
    tool = dict(toolCallId="call-1", kind="read", title="Read file", status="pending")
    controls = [dict(kind="allow_once", optionId="once", name="Allow"),
                dict(kind="reject_once", optionId="no", name="Deny")]
    p = dict(toolCall=tool, options=controls, sessionId="s")
    if case == "choice":
        tool["toolCallId"] = "interaction_1"
    if case == "external":
        tool["toolCallId"] = "mcp-1"
    if case == "mcp":
        tool["_meta"] = {"mcp": True}
    if case == "unknown_tool":
        tool["kind"] = "other"
    if case == "other_session":
        p["sessionId"] = "foreign"
    if case == "other_turn":
        p["turnId"] = "previous"
    if case == "always":
        controls[0]["kind"] = "allow_always"
    if case == "duplicate":
        controls.append(dict(controls[0], optionId="another"))
    if case == "warning":
        controls[1]["_meta"] = {"agy.security.warning": {}}
    if case == "stale":
        tool["status"] = "completed"
    if case == "untyped":
        del tool["kind"]
    method = "authenticate" if case == "auth_request" else "session/request_permission"
    send(id=number, method=method, params=p)


def update(kind, **data):
    send(method="session/update", params=dict(sessionId="s", update=dict(sessionUpdate=kind, **data)))


def dispatched(prompt):
    assert "Approved fixture only" in prompt
    payload = json.JSONDecoder().raw_decode(prompt.split("Approved Work Slice (JSON): ", 1)[1])[0]
    assert payload["attempt"]["attempt_id"] == Path.cwd().name
    (here / "cwd").write_text(str(Path.cwd()))
    (here / "op").write_text(payload["operation"])
    if case == "child" and native:
        (here / "child").write_text("ready")
        time.sleep(25)
    elif case == "child":
        pid = os.fork()
        if not pid:
            try:
                os.setsid()
            except PermissionError:
                pass
            time.sleep(25)
            os._exit(1)
        (here / "child.tmp").write_text(str(pid))
        (here / "child.tmp").replace(here / "child")
        time.sleep(25)
    if case == "eof":
        sys.exit(4)
    if case == "duplicate_field":
        print('{"id":5,"result":{"stopReason":"end_turn","stopReason":"end_turn"}}', flush=True)
        sys.exit(6)
    if case == "malformed":
        print("{", flush=True)
        sys.exit(5)


visible = "x" * 32769 if case == "large" else "visible"
if case == "secret_echo":
    visible = "PRIVATE_FIXTURE_ONLY"
elif case == "worktree_path":
    visible = f"Updated {os.getcwd()}/status.txt"
model, effort = "initial", "low"
for line in sys.stdin:
    req = json.loads(line)
    method = req.get("method")
    if not method:
        if req.get("result", {}).get("outcome") != {"outcome": "selected", "optionId": "once"}:
            break
        record("allow_once")
        if case == "repeat" and req["id"] == 99:
            permission(100)
            continue
        update("agent_thought_chunk", content=dict(type="text", text="PRIVATE"))
        update("agent_message_chunk", content=dict(type="text", text=visible))
        send(id=prompt_id, result=dict(stopReason="end_turn"))
        if case == "bad_exit":
            sys.exit(8)
        continue
    record(method)
    p = req.get("params", {})
    if method == "initialize":
        if native:
            result = dict(userAgent="sakti-host/0.176.0 (Linux; x86_64)",
                          platformOs="linux", platformFamily="unix",
                          codexHome="/other" if case == "wrong_home" else os.environ["CODEX_HOME"])
        else:
            assert p["protocolVersion"] == 1 and not p["clientCapabilities"]
            result = dict(protocolVersion=1, agentCapabilities={},
                          agentInfo=dict(name="wrong" if case == "wrong_server" else "Antigravity ACP Server",
                                         version="1.5.29"))
    elif native and method == "initialized":
        continue
    elif native and method == "account/read":
        assert p["refreshToken"] is False
        result = dict(account=None if case == "auth" else dict(type="apiKey"), requiresOpenaiAuth=True)
    elif native and method == "model/list":
        if p.get("cursor") is None:
            send(id=req["id"], result=dict(data=[dict(id="earlier", hidden=False)], nextCursor="next"))
            continue
        assert p["cursor"] == "next"
        result = dict(data=[dict(id="other" if case == "unoffered" else "selected", hidden=False,
                                 supportedReasoningEfforts=[dict(reasoningEffort="high")])], nextCursor=None)
    elif native and method == "thread/start":
        assert p["cwd"] == str(Path.cwd()) and p["model"] == "selected"
        assert p["approvalPolicy"] == "never" and p["sandbox"] == "danger-full-access"
        assert p["config"]["model_reasoning_effort"] == "high"
        result = dict(thread=dict(id="t", cwd=p["cwd"]), cwd=p["cwd"],
                      model="other" if case == "wrong_model" else "selected",
                      modelProvider="openai", approvalPolicy="never",
                      approvalsReviewer="auto_review" if case == "wrong_reviewer" else "user",
                      sandbox=dict(type="workspaceWrite" if case == "narrow" else "dangerFullAccess"),
                      reasoningEffort="low" if case == "wrong_option" else "high")
        if case == "missing_policy":
            del result["approvalPolicy"]
    elif native and method == "turn/start":
        assert p["threadId"] == "t" and p["cwd"] == str(Path.cwd())
        assert p["sandboxPolicy"] == {"type": "dangerFullAccess"} and p["approvalPolicy"] == "never"
        assert p["model"] == "selected" and p["effort"] == "high"
        dispatched(p["input"][0]["text"])
        if case.startswith("rates_"):
            notice = dict(method="account/rateLimits/updated", params=dict(rateLimits={}))
            if case == "rates_request":
                notice["id"] = 99
            if case == "rates_error":
                notice["error"] = dict(code=-32000)
            if case == "rates_thread":
                notice["params"]["threadId"] = "other"
            if case == "rates_malformed":
                notice["params"]["rateLimits"] = None
            send(**notice)
        send(id=-1 if case == "wrong_response" else req["id"], result=dict(turn=dict(id="turn", status="inProgress")))
        if case in ("approval", "dynamic", "refresh", "unknown"):
            method = {"approval": "item/commandExecution/requestApproval", "dynamic": "item/tool/call",
                      "refresh": "account/chatgptAuthTokens/refresh", "unknown": "future/ask"}[case]
            send(id="ask" if case == "dynamic" else 99, method=method, params={})
            continue
        if case in ("terminal_error", "retry"):
            send(method="error", params=dict(threadId="t", turnId="turn",
                 willRetry=case == "retry", error=dict(message="synthetic")))
        send(method="account/rateLimits/updated", emittedAtMs=456, params=dict(rateLimits={}))
        link = dict(threadId="other" if case == "foreign_thread" else "t",
                    turnId="wrong" if case == "foreign_turn" else "turn", itemId="m")
        send(method="item/reasoning/textDelta", params=dict(link, delta="PRIVATE"))
        send(method="item/agentMessage/delta", params=dict(link, delta=visible))
        send(method="turn/completed", params=dict(threadId="t",
             turn=dict(id="turn", status=case if case in ("failed", "interrupted") else "completed", error=None)))
        if case == "bad_exit":
            sys.exit(8)
        continue
    elif not native and method == "session/new":
        assert p["cwd"] == str(Path.cwd()) and p["mcpServers"] == []
        if case == "auth":
            send(id=req["id"], error=dict(code=-32000, message="PRIVATE"))
            continue
        if case == "early":
            permission(99)
        result = dict(sessionId="s", configOptions=options())
    elif not native and method == "session/set_config_option":
        assert p["sessionId"] == "s"
        if p["configId"] == "model" and case != "wrong_model":
            model = p["value"]
        if p["configId"] == "thought_level" and case != "wrong_option":
            effort = p["value"]
        result = dict(configOptions=options())
    elif not native and method == "session/prompt":
        assert p["sessionId"] == "s" and (model, effort) == ("selected", "high")
        dispatched(p["prompt"][0]["text"])
        prompt_id = req["id"]
        if case == "mode_changed":
            update("current_mode_update", currentModeId="plan")
        if case == "late":
            send(id=prompt_id, result=dict(stopReason="end_turn"))
        permission(99)
        continue
    elif method in ("turn/interrupt", "session/cancel"):
        break
    else:
        raise AssertionError(method)
    send(id=req["id"], result=result)
