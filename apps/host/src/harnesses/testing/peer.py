#!/usr/bin/env python3
"""Private controlled ACP peer. Never reaches a provider or reads credentials."""
import json, os, pathlib, sys, time
here = pathlib.Path(__file__).resolve().parent
mode = (here / "mode").read_text().strip() if (here / "mode").exists() else "normal"
def frame(data):
    data = (json.dumps(dict(jsonrpc="2.0", **data), separators=(",", ":")) + "\r\n").encode()
    sys.stdout.buffer.write(data[:3]); sys.stdout.buffer.flush()
    sys.stdout.buffer.write(data[3:]); sys.stdout.buffer.flush()
def update(kind, text):
    frame(dict(method="session/update", params=dict(sessionId="fixture", update=dict(
        sessionUpdate=kind, content=dict(type="text", text=text)))))
def options(model, effort):
    return [dict(id=k, type="select", category=k, name=k, currentValue=v,
        options=[dict(value=a,name=a) for a in vs]) for k,v,vs in
        [("model",model,["a","b"]),("reasoning_effort",effort,["low","high"])]]
m, effort = "a","low"
for line in sys.stdin:
    req=json.loads(line); method=req.get("method")
    if not method: continue
    with (here / "calls").open("a") as f: f.write(method+"\n")
    if method=="initialize":
        if mode=="malformed": print("{oops",flush=True); break
        if mode=="oversized": print("x"*1048577,flush=True); break
        if mode=="init_hang": time.sleep(90)
        if mode=="init_auth": frame(dict(id=req["id"],error=dict(code=-32000,message="private")));continue
        version = os.getenv("SAKTI_TEST_PEER_VERSION", "3.2.1")
        name = "@mistralai/mistral-vibe" if version == "3.2.1" else "controlled"
        result=dict(protocolVersion=1,agentInfo=dict(name=name,version=version),agentCapabilities={})
    elif method=="_auth/status":
        result=dict(authenticated=mode!="auth",configError=None)
    elif method=="session/new":
        assert req["params"]["mcpServers"]==[]
        if "VIBE_HOME" in os.environ:
            assert os.environ.get("VIBE_ENABLED_TOOLS")=='["re:^$"]'
            assert os.environ.get("VIBE_DISABLED_TOOLS")=='["*"]'
            assert os.environ.get("VIBE_ENABLE_MCP")=="false" and os.environ.get("VIBE_ENABLE_CONNECTORS")=="false"
        if mode=="auth":frame(dict(id=req["id"],error=dict(code=-32000,message="secret_should_not_escape")));continue
        result=dict(sessionId="fixture",configOptions=options(m,effort))
    elif method=="session/set_config_option":
        if mode!="ignore":
            if req["params"]["configId"]=="model":m=req["params"]["value"]
            else:effort=req["params"]["value"]
        result=dict(configOptions=options(m,effort))
    elif method=="session/prompt":
        if mode=="exit":sys.exit(7)
        if mode=="flood":sys.stderr.write("x"*2097152);sys.stderr.flush()
        if mode=="child":
            pid=os.fork()
            if pid==0:
                try:os.setsid()
                except PermissionError:pass
                time.sleep(240);os._exit(0)
            (here/"child.pid").write_text(str(pid));time.sleep(240)
        if mode=="config":assert (m,effort)==("b","high")
        with (here/"prompt").open("w") as f:json.dump(req["params"]["prompt"],f)
        update("agent_thought_chunk","not for presentation")
        update("agent_message_chunk","x"*32768 if mode in ("max","excess") else "hello")
        if mode=="excess":update("agent_message_chunk","x")
        result=dict(stopReason="end_turn")
    elif method=="session/cancel": continue
    else:raise AssertionError(method)
    frame(dict(id=req["id"],result=result))
