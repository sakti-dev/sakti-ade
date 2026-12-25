"""Installed app-server transport double. Sakti, SQLite, Git, MCP, scope and helper are real."""
import json
import os
from pathlib import Path
import socket
import sys
import uuid

base = Path(sys.argv[0]).parent
home = Path(os.environ["CODEX_HOME"])
model = "fixture-codex"
if sys.argv[1:] == ["debug", "models", "--bundled"]:
    print(json.dumps({"models": [{"slug": model}, {"slug": model+"-b"}]}))
    sys.exit(0)

def emit(obj):
    print(json.dumps(obj), flush=True)

def args():
    cfg = {}
    for i, arg in enumerate(sys.argv):
        if arg == "-c":
            dotted, raw = sys.argv[i + 1].split("=", 1)
            keys, target = dotted.split("."), cfg
            for k in keys[:-1]:
                target = target.setdefault(k, {})
            target[keys[-1]] = json.loads(raw)
    return cfg

cfg = args()
def mcp(method, params):
    with socket.socket(socket.AF_UNIX) as s:
        s.connect(str(bridge))
        f = s.makefile("rwb", buffering=0)
        def write(msg):
            f.write((json.dumps({"jsonrpc":"2.0", **msg}) + "\n").encode())
        write({"id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"continuity-test","version":"1"}}})
        assert "result" in json.loads(f.readline())
        write({"method":"notifications/initialized"})
        write({"id":2,"method":method,"params":params})
        return json.loads(f.readline())["result"]

def log(obj):
    with (base / "codex-events").open("a") as f:
        f.write(json.dumps(obj) + "\n")

for line in sys.stdin:
    msg = json.loads(line)
    if "id" not in msg:
        continue
    meth, p = msg["method"], msg.get("params") or {}
    def reply(obj):
        emit({"id":msg["id"],"result":obj})
    if meth == "initialize":
        reply({"platformOs":"linux","platformFamily":"unix","codexHome":str(home),"userAgent":"codex/0.176.0 (fixture)"})
    elif meth == "account/read":
        workspace = "other" if (base/"wrong-account").exists() else "ws"
        reply({"account":{"type":"chatgpt"},"requiresOpenaiAuth":True,"userId":"usr","workspaceRouting":{"chatgptAccountId":workspace}})
    elif meth == "model/list":
        reply({"data":[{"id":m,"hidden":False,"displayName":m} for m in [model, model+"-b"]],"nextCursor":None})
    elif meth == "config/read":
        projection = dict(cfg, tools={"web_search":None})
        meta = {"name":{"type":"sessionFlags"},"version":"sha256:fixture"}
        reply({"config":projection,"origins":{f"tools.{k}.enabled":meta for k in ["update_plan","experimental_request_user_input"]},
               "layers":[dict(meta, config=cfg)]})
    elif meth in ("thread/start","thread/resume"):
        restored = meth == "thread/resume"
        assert p["cwd"] == os.getcwd() and not list(Path.cwd().iterdir())
        selected_model = p["model"]
        assert selected_model in [model, model+"-b"]
        assert "baseInstructions" not in p and "sakti_codemode" in p["developerInstructions"]
        assert cfg["approval_policy"] == "never" and cfg["sandbox_mode"] == "read-only"
        assert p["config"]["mcp_servers"] == cfg["mcp_servers"]
        bridge = Path(cfg["mcp_servers"]["sakti"]["command"]).parent / "mcp"
        assert [r["name"] for r in mcp("tools/list", {})["tools"]] == ["sakti_codemode"]
        if meth == "thread/start":
            assert p["ephemeral"] is False
            tid = str(uuid.uuid4())
            path = home / "sessions/2026/01/01" / ("rollout-fixture-" + tid + ".jsonl")
            path.parent.mkdir(parents=True)
            path.write_text(json.dumps({"type":"session_meta","payload":{"id":tid,"cwd":os.getcwd(),"model_provider":"openai"}})+"\n")
            records = []
        else:
            assert "ephemeral" not in p and p["excludeTurns"]
            tid = p["threadId"]
            (path,) = (home/"sessions").rglob("*-" + tid + ".jsonl")
            records = [json.loads(x)["payload"] for x in path.read_text().splitlines()[1:]]
            assert records and records[-1]["tool_result"] == "read guidance"
        log({"method":meth,"thread":tid,"bridge":str(bridge),"prior_tools":len(records)})
        if (base/"wrong-thread").exists() and meth == "thread/resume":
            tid = str(uuid.uuid4())
        reply({"thread":{"id":tid,"cwd":os.getcwd(),"status":{"type":"idle"},"ephemeral":False},"cwd":os.getcwd(),
               "model":selected_model,"modelProvider":"openai","approvalPolicy":"never","approvalsReviewer":"user",
               "sandbox":{"type":"readOnly","networkAccess":False},"reasoningEffort":None})
    elif meth == "mcpServerStatus/list":
        assert p["threadId"] == tid
        reply({"data":[{"name":"sakti","tools":{"sakti_codemode":{}}}],"nextCursor":None})
    elif meth == "thread/turns/list":
        assert p["threadId"] == tid and p["sortDirection"] == "desc"
        rows = [{"id":r["id"],"status":"completed","error":None} for r in reversed(records)]
        if (base/"stale-history").exists() and len(records) == 1 and restored:
            rows[0]["id"] = str(uuid.uuid4())
        reply({"data":rows,"nextCursor":None})
    elif meth == "thread/read":
        reply({"thread":{"id":tid,"path":str(path),"status":{"type":"idle"}}})
    elif meth == "turn/start":
        assert p["threadId"] == tid and len(p["input"]) >= 1
        prompt = [i["text"] for i in p["input"]]
        assert all("Project Onboarding agent" not in u for u in prompt)
        if records:
            assert prompt[-1] == 'literal "hello" <again>?', prompt
            # The preceding turn emitted contextCompaction. A context update
            # can refresh the compacted view without replaying user history.
            assert len(prompt) <= 2, prompt
            if len(prompt) == 2:
                assert prompt[0].startswith("Changed Host turn context (data): "), prompt
                assert "Completed Host exchanges (JSON): " not in prompt[0], prompt
        if not records and prompt[-1] in ("switch B", "return A"):
            seed, = [u for u in prompt if u.startswith("Completed Host exchanges (JSON): ")]
            prior = json.loads(seed.split(": ", 1)[1])
            assert any("Read project guidance." in row["assistant"] for row in prior)
            if prompt[-1] == "return A":
                assert any(row["user"] == "switch B" for row in prior)
        log({"method":meth,"user":prompt[-1],"thread":tid})
        turn = str(uuid.uuid4())
        reply({"turn":{"id":turn,"status":"inProgress"}})
        def note(method, **kw):
            emit({"method":method,"params":dict(threadId=tid,turnId=turn,**kw)})
        if (base/"tool-typo").exists():
            dynamic = {"id":"typo","type":"dynamicToolCall","tool":"sakaki","status":"inProgress"}
            note("item/started",item=dynamic)
            emit({"id":"typo-request","method":"item/tool/call",
                  "params":{"threadId":tid,"turnId":turn,"callId":"typo","tool":"sakaki","arguments":{}}})
            denied = json.loads(sys.stdin.readline())
            assert denied["id"] == "typo-request" and denied["result"]["success"] is False
            assert "Call sakti_codemode" in denied["result"]["contentItems"][0]["text"]
            note("item/completed",item=dict(dynamic,status="failed",success=False))
            unknown_mcp = {"id":"mcp-typo","type":"mcpToolCall","server":"sakti","tool":"sakaki","status":"inProgress"}
            note("item/started",item=unknown_mcp)
            invalid = mcp("tools/call", {"name":"sakaki","arguments":{}})
            assert invalid["isError"] and "Call sakti_codemode" in invalid["content"][0]["text"]
            note("item/completed",item=dict(unknown_mcp,status="failed"))
        item = {"id":"call","type":"mcpToolCall","server":"sakti","tool":"sakti_codemode"}
        note("item/started",item=item)
        project = ",project:'33333333-3333-4333-8333-333333333333'" if (base/"mission-leader").exists() else ""
        out = mcp("tools/call", {"name":"sakti_codemode","arguments":{"label":"Read guidance","code":"return await read({path:'AGENTS.md'" + project + "});"}})
        # Match the installed Codex default when both MCP fields are present.
        model_output = out.get("structuredContent", out["content"][0]["text"])
        assert "continuity marker" in model_output and "Script completed" in model_output, out
        note("item/completed",item=item)
        if (base/"lose-reply").exists():
            sys.exit(0)
        row = {"id":turn,"tool_result":"read guidance"}
        records.append(row)
        with path.open("a") as f:
            f.write(json.dumps({"type":"event_msg","payload":row}) + "\n")
        note("item/completed",item={"type":"contextCompaction","id":"compact"})
        note("thread/tokenUsage/updated",tokenUsage={"modelContextWindow":10000,"last":{"totalTokens":6500},"total":{"totalTokens":99000}})
        note("item/agentMessage/delta",itemId="reply",delta="Read project guidance.")
        note("turn/completed",turn={"id":turn,"status":"completed","error":None})
    else:
        raise AssertionError(meth)
