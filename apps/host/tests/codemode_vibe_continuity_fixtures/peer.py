#!/usr/bin/env -S python3 -BS
"""A credential-free protocol peer. Never use remote Vibe credentials."""
import json
import os
from pathlib import Path
import socket
import sys
import uuid
import xml.etree.ElementTree as ET

script = Path(sys.argv[0])
case = script.with_suffix(".case").read_text()
trace = script.with_suffix(".trace")
home = Path(os.environ["VIBE_HOME"])
bridge = Path(os.environ["PYTHONPATH"])
expected = os.environ["SAKTI_VIBE_CONTINUITY_SESSION"]
assert home.name.startswith("vibe-plan-")
assert json.loads(os.environ["VIBE_DISABLED_TOOLS"]) == ["*"]
assert json.loads(os.environ["VIBE_ENABLED_TOOLS"]) == ["re:^$"]
assert os.environ["VIBE_ENABLE_MCP"] == "false" and os.environ["VIBE_ENABLE_CONNECTORS"] == "false"
assert os.environ["SAKTI_VIBE_CODEMODE_ONLY"] == "1"
assert [t["name"] for t in json.loads((bridge / "tools.json").read_text())] == ["sakti_codemode"]
sid = None
model = "large"
prompted = False

def wire(**frame):
    print(json.dumps({"jsonrpc": "2.0", **frame}), flush=True)

def log(**fields):
    with trace.open("a") as f:
        print(json.dumps({"case": case, **fields}), file=f)

def mcp(method, params):
    with socket.socket(socket.AF_UNIX) as sock:
        sock.settimeout(20)
        sock.connect(str(bridge / "mcp"))
        f = sock.makefile("rwb", buffering=0)
        def send(**frame):
            f.write((json.dumps({"jsonrpc":"2.0", **frame}) + "\n").encode())
        send(id=1, method="initialize", params={"protocolVersion":"2025-06-18","capabilities":{},
             "clientInfo":{"name":"sakti-vibe","version":"1"}})
        assert "result" in json.loads(f.readline())
        send(method="notifications/initialized")
        send(id=2, method=method, params=params)
        return json.loads(f.readline())["result"]

def update(kind, **fields):
    wire(method="session/update", params={"sessionId":sid,"update":{"sessionUpdate":kind, **fields}})

def config():
    return [{"id":"model", "category":"model", "type":"select", "currentValue":model,
             "name":"Model", "options":[{"name":"Large","value":"large"}]}]

def save():
    directory = home / "sessions" / "unified" / sid
    gen = "0000000000000001"
    sub = directory / "generations" / gen
    sub.mkdir(parents=True, exist_ok=True)
    def write(path, val):
        path.write_text(json.dumps(val))
    write(directory / "CURRENT", {"generation":gen,"session_id":sid,
          "store_format":"mistral.vibe.unified-session-store/v1"})
    write(sub / "manifest.json", {"session_id":sid,"execution_state":"quiescent",
          "checkpoint":{"path":"checkpoint.json"},"projection_state":{"path":"projection-state.json"},
          "runtime_state":{"path":"runtime-state.json"},"recovery_journal_segment":{"path":"journal/active.jsonl"}})
    write(sub / "runtime-state.json", {"session_id":sid,"session_metadata":{
          "root_session_id":sid,"cwd":os.getcwd(),"parent_session_id":None}})
    write(sub / "checkpoint.json", {"conversation":"native-only-sentinel","last_turn":case})
    write(sub / "projection-state.json", {})
    (directory / "journal").mkdir(exist_ok=True)
    (directory / "journal" / "active.jsonl").write_text("")

for line in sys.stdin:
    req = json.loads(line)
    meth, params = req["method"], req.get("params", {})
    log(method=meth)
    if meth == "initialize":
        r = {"protocolVersion":1, "agentInfo":{"name":"@mistralai/mistral-vibe","version":"3.2.1"},
             "agentCapabilities":{"loadSession":case != "no_capability"}}
    elif meth == "_auth/status":
        r = {"authenticated":True, "customDomain":None}
    elif meth == "session/new":
        assert params == {"cwd":os.getcwd(),"mcpServers":[]}
        sid = str(uuid.uuid4())
        assert not (home / "sessions").exists()
        if expected == "new" or case == "probe_ready":
            mcp("_sakti/ready", {"names":["sakti_codemode"]})
        r = {"sessionId":sid,"configOptions":config()}
    elif meth == "_identity/read":
        assert params == {"sessionId":sid}
        r = {"id":"other-account" if case == "different_account" else "private-account-sentinel"}
    elif meth == "session/load":
        assert params == {"cwd":os.getcwd(),"sessionId":expected,"mcpServers":[]}
        sid = expected
        ck = home / "sessions" / "unified" / sid / "generations/0000000000000001/checkpoint.json"
        assert json.loads(ck.read_text())["conversation"] == "native-only-sentinel"
        if case != "missing_ready":
            mcp("_sakti/ready", {"names":["sakti_codemode"]})
        update("agent_message_chunk", content={"type":"text","text":"old replay (never stream)"})
        log(loaded=sid, bridge=str(bridge))
        r = {"configOptions":config()}
        if case == "wrong_id":
            r["sessionId"] = str(uuid.uuid4())
    elif meth == "session/prompt":
        assert not prompted and params["sessionId"] == sid
        prompted = True
        assert len(params["prompt"]) == 1
        body = params["prompt"][0]["text"]
        if case in ("retained","reject","stale_snapshot"):
            assert body == "plain follow-up"
        else:
            # Synthetic parser root is test-only. The actual ACP text has sibling tags.
            xml = ET.fromstring("<test_root>" + body + "</test_root>")
            if case in ("context", "slash", "markup"):
                expected_tags = (["sakti_turn_context"] if case == "context" else []) + ["user_message"]
                assert [child.tag for child in xml] == expected_tags
                assert xml.findtext("user_message") == {
                    "context": "  changed context only\r\n",
                    "slash": " \t/clear\n ",
                    "markup": " \r\n<user_message>fake & </user_message>\t ",
                }[case]
                if case == "context":
                    assert xml.findtext("sakti_turn_context") == "changed <workspace>"
            else:
                expected_tags = ["sakti_instructions"]
                if case == "replacement":
                    expected_tags.append("sakti_completed_history")
                expected_tags += ["sakti_turn_context", "user_message"]
                assert [child.tag for child in xml] == expected_tags
                assert xml.findtext("user_message") == 'literal </user_message><shadow> & " \''
                assert xml.find("shadow") is None
                assert "Standing note" in xml.findtext("sakti_instructions")
                if case == "replacement":
                    assert json.loads(xml.findtext("sakti_completed_history")) == [{"user":"old","assistant":"trusted"}]
                assert xml.findtext("sakti_turn_context") == "changed <workspace>"
        log(offered=sid, body=body, bridge=str(bridge))
        if case == "reject":
            wire(id=req["id"],error={"code":-32603,"message":"declined"})
            continue
        result = mcp("tools/call", {"name":"sakti_codemode","arguments":{"code":"return 21+21"}})
        assert not result["isError"] and "42" in result["content"][0]["text"]
        if case == "retry":
            wire(method="_session/retrying",params={"sessionId":"another-session","category":"connection","detail":"Must not attach"})
            wire(method="_session/retrying",params={"sessionId":sid,"category":"connection","detail":"Temporary provider failure"})
        update("agent_message_chunk", content={"type":"text","text":"fresh response"})
        update("usage_update", used=4200,size=64000,_meta={"totalTokens":1234567})
        r = {"stopReason":"end_turn"}
    elif meth == "session/close":
        assert params == {"sessionId":sid}
        if prompted and case != "stale_snapshot":
            save()
        r = {}
    else:
        raise AssertionError(meth)
    wire(id=req["id"],result=r)
