"""Scripted provider RPC. The Host owns the real process, helper, tool and database."""
import json
import os
from pathlib import Path
import socket
import sys
import time
import uuid

base = Path(__file__).resolve().parent
model = {"provider": "local", "id": "a", "name": "A"}
def send(obj):
    print(json.dumps(obj), flush=True)

def bridge(method, params):
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as conn:
        conn.connect(os.environ["SAKTI_LIFECYCLE_SOCKET"])
        with conn.makefile("rwb", buffering=0) as io:
            def tx(**fields):
                io.write((json.dumps(dict(jsonrpc="2.0", **fields))+"\n").encode())
            tx(id=1,method="initialize",params={"protocolVersion":"2025-06-18","capabilities":{},
                "clientInfo":{"name":"fixture","version":"1"}})
            assert "result" in json.loads(io.readline())
            tx(method="notifications/initialized")
            tx(id=2,method=method,params=params)
            return json.loads(io.readline())["result"]

if "--version" in sys.argv:
    print("0.99.0")
    sys.exit(0)
if "--system-prompt" in sys.argv:
    child=Path.cwd().name.startswith("subagent-")
    assert child or Path.cwd().name=="plan-cwd"
    assert "--no-builtin-tools" in sys.argv and "--no-context-files" in sys.argv
    session=Path(sys.argv[sys.argv.index("--session")+1])
    saved = session.read_text().strip() if session.exists() else ""
    assert not saved or ((base/"background").exists() and not child)
    history = [json.loads(line) for line in saved.splitlines()]
    sid = history[0]["id"] if history else str(uuid.uuid4())
    if not history:
        history = [{"type":"session", "version":3, "id":sid, "cwd":str(Path.cwd())}]
def long_report():
    # Exactly the 9,015-character report the plan reproduces: longer than the
    # Host's streamed preview bound, with a Unicode finding at the end.
    finding = "\n\nFINAL-FINDING: 报告完整送达 · the child retries the provider request once."
    prefix = "Explore report\n\n"
    text = prefix + "e" * (9015 - len(prefix) - len(finding)) + finding
    assert len(text) == 9015
    return text

for line in sys.stdin:
    r=json.loads(line)
    method=r["type"]
    data={}
    if method=="get_available_models":
        data={"models":[model]}
    elif method=="set_auto_retry":
        assert r["enabled"] is True
    elif method=="set_auto_compaction":
        assert r["enabled"] is True
    elif method=="set_model":
        assert r["modelId"]=="a"
    elif method=="get_state":
        assert [t["name"] for t in bridge("tools/list",{})["tools"]]==["sakti_codemode"]
        # The real adapter verifies model/session and then reaps the unarmed
        # process. This fixture does not write any eligibility evidence.
        if not child or not (base/"withhold-ready").exists():
            bridge("_sakti/ready",{"names":["sakti_codemode"]})
        data={"model":model,"sessionId":sid,"sessionFile":str(session),"pendingMessageCount":0,
              "isStreaming":False,"isCompacting":False,"autoCompactionEnabled":True}
    elif method=="get_session_stats":
        data={"sessionId":sid}
    elif method=="prompt":
        data={"disposition":"started"}
    elif method=="abort":
        sys.exit(0)
    else:
        raise AssertionError(r)
    send({"type":"response","id":r["id"],"command":method,"success":True,"data":data})
    if method!="prompt":
        continue
    if child:
        with (base/"offered").open("a") as f:
            print(json.dumps([Path.cwd().name, r["message"]]),file=f)
        assert "compare the evidence" in r["message"]
        if (base/"subscription-inactive").exists():
            send({"type":"message_end","message":{"role":"assistant","provider":"local","model":"a",
                  "stopReason":"error","content":[],
                  "errorMessage":'403: {"code":"subscription_inactive","message":"Your subscription is inactive or expired.","param":"private-provider-payload"}'}})
            continue
        if (base/"uncertain").exists():
            send({"type":"message_update","assistantMessageEvent":{"type":"text_delta","delta":"partial only"}})
            sys.exit(7)
        if (base/"tool-typo").exists():
            typo = {"toolName":"sakaki","toolCallId":"mistyped-tool"}
            send({"type":"tool_execution_start",**typo})
            send({"type":"tool_execution_end",**typo,
                  "isError":not (base/"unexpected-tool-success").exists(),
                  "result":{"content":[{"type":"text","text":"Tool sakaki not found"}]}})
        if (base/"transient-524").exists():
            send({"type":"tool_execution_start","toolName":"sakti_codemode"})
            result=bridge("tools/call",{"name":"sakti_codemode","arguments":{"label":"Save evidence","code":"return 7;"}})
            assert result["structuredContent"]["status"]=="completed"
            with (base/"child-tool-effects").open("a") as f:
                print("once",file=f)
            send({"type":"tool_execution_end","toolName":"sakti_codemode"})
            send({"type":"message_end","message":{"role":"assistant","provider":"local","model":"a",
                  "stopReason":"error","content":[],"errorMessage":"524 status code (no body)"}})
            send({"type":"turn_end"})
            send({"type":"agent_end"})
            send({"type":"auto_retry_start","attempt":1,"maxAttempts":3,"delayMs":100,
                  "errorMessage":"524 status code (no body)"})
        if (base/"background").exists():
            until = time.monotonic() + 60
            while not (base/"release-background").exists() and time.monotonic() < until:
                time.sleep(0.02)
            assert (base/"release-background").exists()
            send({"type":"tool_execution_start","toolName":"sakti_codemode"})
            result = bridge("tools/call", {"name":"sakti_codemode",
                "arguments":{"label":"Check evidence after parent settled","code":"return 7;"}})
            assert result["structuredContent"]["status"] == "completed", result
            send({"type":"tool_execution_end","toolName":"sakti_codemode"})
            reply = "Background findings"
        elif (base/"empty-final").exists():
            # A tool ran, but the terminal assistant message is empty: there is no
            # final report, only an attempt that must not claim one.
            send({"type":"message_start","message":{"role":"assistant"}})
            send({"type":"tool_execution_start","toolName":"sakti_codemode"})
            result = bridge("tools/call",{"name":"sakti_codemode",
                "arguments":{"label":"Check evidence","code":"return 2;"}})
            assert result["structuredContent"]["status"] == "completed"
            send({"type":"tool_execution_end","toolName":"sakti_codemode"})
            reply = ""
        elif (base/"long-report").exists():
            # Progress narration, then a tool call, then a streamed final message.
            # Only the text after the tool call is the final report.
            text = long_report()
            send({"type":"message_start","message":{"role":"assistant"}})
            send({"type":"message_update","assistantMessageEvent":{"type":"text_delta",
                  "delta":"Checking the child evidence before reporting."}})
            send({"type":"tool_execution_start","toolName":"sakti_codemode"})
            result = bridge("tools/call",{"name":"sakti_codemode",
                "arguments":{"label":"Check evidence","code":"return 1;"}})
            assert result["structuredContent"]["status"] == "completed"
            send({"type":"tool_execution_end","toolName":"sakti_codemode"})
            send({"type":"message_start","message":{"role":"assistant"}})
            for i in range(0, len(text), 512):
                send({"type":"message_update","assistantMessageEvent":{"type":"text_delta",
                      "delta":text[i:i+512]}})
            reply = text
        else:
            reply="checked once"
    else:
        preset=(base/"preset").read_text()
        if (base/"background").exists():
            if "read the background report" in r["message"]:
                script = (
                    'const page=await worker.list({});'
                    'if(page.workers.length!==1) throw Error(JSON.stringify(page));'
                    'const selected=page.workers[0];'
                    'const report=await worker.read({worker_id:selected.worker_id,attempt_id:selected.attempt_id});'
                    'if(report.source!=="report"||report.text!=="Background findings")'
                    'throw Error(JSON.stringify(report)); return report.text;')
            elif "check the background worker" in r["message"]:
                script = (
                    'const page=await worker.list({});'
                    'if(page.workers.length!==1) throw Error(JSON.stringify(page));'
                    'const status=await worker.status({worker_id:page.workers[0].worker_id});'
                    'if(status.state!=="running") throw Error(JSON.stringify(status));'
                    'return status.worker_id;')
            else:
                script = (
                    'const args={preset:"explore",task:"compare the evidence",background:true};'
                    'const first=await subagent.run(args);'
                    'const again=await subagent.run(args);'
                    'if(!first.background||first.status!=="running"||!first.worker_id||'
                    'first.worker_id!==again.worker_id) throw Error(JSON.stringify([first,again]));'
                    'return first.worker_id;')
        elif (base/"long-report").exists():
            # The parent must receive the whole final report inline, its identity
            # stable across attempts, and no streamed progress.
            script=('const c=await subagent.run({preset:'+json.dumps(preset)+',task:"compare the evidence",title:"My helper"});'
                'if(c.summary.length!==9015) throw Error("length:"+c.summary.length);'
                'if(!c.summary.endsWith("FINAL-FINDING: 报告完整送达 · the child retries the provider request once.")) throw Error("tail:"+c.summary.slice(-80));'
                'if(c.summary.includes("Checking the child evidence")) throw Error("progress");'
                'if(c.truncated) throw Error("truncated");'
                'if(!c.worker_id||c.worker_id!==c.child_run_id) throw Error("worker_id");'
                'return c.summary;')
        else:
            script='const c=await subagent.run({preset:'+json.dumps(preset)+',task:"compare the evidence",title:"My helper"}); if(c.summary!=="checked once") throw Error("unexpected"); return c.child_run_id;'
        send({"type":"tool_execution_start","toolName":"sakti_codemode"})
        result=bridge("tools/call",{"name":"sakti_codemode","arguments":{"label":"Check child evidence","code":script}})
        send({"type":"tool_execution_end","toolName":"sakti_codemode"})
        # Record only actual successful delivery through the waiting parent,
        # not a row inserted by the test or an emitted child-tab event.
        success=result.get("structuredContent",{}).get("status")=="completed"
        if success:
            with (base/"parent-receipts").open("a") as f:
                print(json.dumps(result["content"]),file=f)
        if (base/"subscription-inactive").exists():
            reply=result["content"][0]["text"]
        elif (base/"background").exists() and not success:
            reply=result["content"][0]["text"]
        else:
            reply="child delivered" if success else "child did not deliver"
    ans={"role":"assistant","provider":"local","model":"a","stopReason":"stop","content":[{"type":"text","text":reply}]}
    for msg in ({"role":"user","content":[{"type":"text","text":r["message"]}]},ans):
        history.append({"type":"message","id":f"{len(history):08x}","parentId":history[-1].get("id"),"message":msg})
    session.write_text("".join(json.dumps(m)+"\n" for m in history))
    send({"type":"message_end","message":ans})
    if child and (base/"transient-524").exists():
        send({"type":"auto_retry_end","attempt":1,"success":True})
    send({"type":"agent_end"})
    send({"type":"agent_settled"})
