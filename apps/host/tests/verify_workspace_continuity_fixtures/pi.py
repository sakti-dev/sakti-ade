"""Deterministic native Pi wire peer; only local model processes are replaced."""
import json
import os
from pathlib import Path
import socket
import sys
import time
import uuid

case = Path(__file__).resolve().parent
models = [{"provider": "fixture", "id": name, "name": name} for name in ("a", "b")]
model = models[0]
session = None
history = []
if "--system-prompt" in sys.argv:
    assert "--no-builtin-tools" in sys.argv and "--no-extensions" in sys.argv
    assert "--no-context-files" in sys.argv and Path.cwd().name.startswith("verify-session-")
    system = Path(sys.argv[sys.argv.index("--system-prompt")+1]).read_text()
    session = Path(sys.argv[sys.argv.index("--session")+1])
    if session.is_file():
        history = [json.loads(line) for line in session.read_text().splitlines()]
    reopened = bool(history)
    if not history:
        history = [{"type":"session", "version":3, "cwd":str(Path.cwd()), "id":str(uuid.uuid4())}]
    assert history[0]["cwd"] == str(Path.cwd())

def send(v):
    print(json.dumps(v), flush=True)

def rpc(method, params):
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as peer:
        peer.connect(os.environ["SAKTI_LIFECYCLE_SOCKET"])
        with peer.makefile("rwb", buffering=0) as wire:
            def submit(**m):
                wire.write((json.dumps(dict(jsonrpc="2.0", **m))+"\n").encode())
            submit(id=1,method="initialize",params={"protocolVersion":"2025-06-18","capabilities":{},
                "clientInfo":{"name":"sakti-pi","version":"1"}})
            assert "result" in json.loads(wire.readline())
            submit(method="notifications/initialized")
            submit(id=2,method=method,params=params)
            return json.loads(wire.readline())["result"]

for line in sys.stdin:
    request = json.loads(line)
    method = request["type"]
    result = {}
    if method == "get_available_models":
        result = {"models":models}
    elif method == "set_model":
        assert request["provider"] == "fixture"
        model = next(m for m in models if m["id"] == request["modelId"])
    elif method == "set_auto_compaction":
        assert request["enabled"] is True
    elif method == "get_state":
        assert session is not None
        tools = rpc("tools/list",{})["tools"]
        assert [t["name"] for t in tools] == ["sakti_codemode"]
        # Return an exact session/model state but leave this real process-bound
        # bridge unarmed. Only a confirmed reap can yield positive evidence.
        if not (case/"before-offer").exists():
            rpc("_sakti/ready", {"names":["sakti_codemode"]})
        result = {"model":model,"sessionId":history[0]["id"],"sessionFile":str(session),
            "pendingMessageCount":0,"isStreaming":False,"isCompacting":False,"autoCompactionEnabled":True}
    elif method == "get_session_stats":
        result = {}
    elif method == "prompt":
        result = {"disposition":"started"}
    else:
        assert method in ("set_thinking_level","set_auto_retry","abort"), method
    send({"type":"response","id":request["id"],"command":method,"success":True,"data":result})
    if method != "prompt":
        continue
    msg = request["message"]
    with (case / "verify-wire.jsonl").open("a") as log:
        log.write(json.dumps({"model":model["id"],"restored":reopened,"id":history[0]["id"],
            "message":msg,"system":system,"cwd":str(Path.cwd())})+"\n")
    if (case/"queue-question").is_file():
        (case/"reached-question").touch()
        deadline = time.monotonic() + 20
        while (case/"queue-question").is_file() and time.monotonic() < deadline:
            time.sleep(0.01)
        assert not (case/"queue-question").is_file()
    send({"type":"tool_execution_start","toolName":"sakti_codemode"})
    answer = rpc("tools/call", {"name":"sakti_codemode","arguments":{
        "label":"Read candidate", "code":"""
          const p = '33333333-3333-4333-8333-333333333333';
          const r = await read({project:p,path:'source.txt'});
          if (!JSON.stringify(r).includes('reviewed fixture')) throw Error('wrong evidence');
          return 'verified read';
        """}})
    assert answer["structuredContent"]["status"] == "completed", answer
    send({"type":"tool_execution_end","toolName":"sakti_codemode"})
    if (case / "after-offer").is_file():
        # This turn has used an actual pinned tool: never issue it again.
        sys.exit(7)
    send({"type":"tool_execution_start","toolName":"sakti_codemode"})
    result = rpc("tools/call", {"name":"sakti_codemode","arguments":{
        "label":"Return findings","code":"const v=await verify.submit_verdict({verdict:'passed',summary:'Checked pinned evidence.'}); if (!v.submitted) throw Error('No verdict receipt'); return v;"}})
    assert result["structuredContent"]["status"] == "completed",result
    send({"type":"tool_execution_end","toolName":"sakti_codemode"})
    answer = {"role":"assistant","provider":"fixture","model":model["id"],"stopReason":"stop",
        "content":[{"type":"text","text":"Checked pinned evidence."}]}
    for m in ({"role":"user","content":[{"type":"text","text":msg}]},answer):
        parent = history[-1].get("id") if len(history)>1 else None
        history.append({"type":"message","id":f"{len(history):08x}","parentId":parent,"message":m})
    session.write_text("".join(json.dumps(r)+"\n" for r in history))
    send({"type":"message_end","message":answer})
    send({"type":"agent_end"})
    send({"type":"agent_settled"})
