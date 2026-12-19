"""Credential-free ACP peer. No shell, network, database or lifecycle mutations."""
import json
import os
from pathlib import Path
import subprocess
import sys
import time
import tomllib
import traceback

ROOT = Path(os.environ["HOME"])
HOME = Path(os.environ["VIBE_HOME"])
CWD = Path.cwd()
WORKER = Path(__file__).name == "vibe-acp"
SESSION = "fixture"
STATE = {"model": "small", "mode": "ask"}
PARENT = os.getppid()
MODE = (ROOT / "toolkit-case").read_text() if (ROOT / "toolkit-case").exists() else ""


def send(**message):
    print(json.dumps(dict(jsonrpc="2.0", **message)), flush=True)


def record(label, **fields):
    with (ROOT / "calls").open("a") as log:
        print(label, file=log)
    with (ROOT / "events").open("a") as log:
        print(json.dumps(dict(label=label, cwd=str(CWD), **fields)), file=log)
    # No sleeps for correctness. Rust observes the live HTTP state and releases
    # us; die on parent loss even if a failed assertion abandons the barrier.
    hold = ROOT / f"hold-{label}"
    if hold.exists():
        (ROOT / f"reached-{label}").touch()
        deadline = time.monotonic() + 30
        while hold.exists():
            if os.getppid() != PARENT or time.monotonic() > deadline:
                raise RuntimeError(f"abandoned {label}")
            time.sleep(0.02)


def git(*args):
    assert WORKER
    return subprocess.check_output(
        [str(ROOT / "git"), "-c", "core.hooksPath=/dev/null", "-c", "user.name=Worker",
         "-c", "user.email=worker@example.invalid", *args],
        text=True, timeout=6, env={
            "PATH": str(ROOT), "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": "/dev/null",
            "GIT_ALLOW_PROTOCOL": "", "GIT_AUTHOR_DATE": "2025-01-01T00:00:00Z",
            "GIT_COMMITTER_DATE": "2025-01-01T00:00:00Z",
        }).strip()


def implement(text):
    assert STATE == {"model": "large", "mode": "auto-approve"}
    task = json.loads(text.split("Approved Work Slice (JSON): ", 1)[1])
    assert "worker_chat" not in task
    build, attempt = task["build"], task["attempt"]
    mid, aid, sid = build["mission_id"], attempt["attempt_id"], attempt["slice_id"]
    assert CWD == ROOT / "data" / "missions" / mid / "workers" / aid
    assert git("branch", "--show-current") == f"sakti/w/{mid}/{aid}"
    assert git("status", "--porcelain") == ""
    assert task["slice"]["id"] == sid
    if MODE in ("shared", "adjust-build"):
        assert sid in ("alpha", "beta", "gamma", "corrected")
        name = sid + ".txt"
        (CWD / name).write_text(sid + "\n")
        git("add", "--", name)
        git("commit", "-qm", f"Add {name}")
        record(sid, attempt=attempt, build=build, specification=task["specification"])
        return f"Committed {sid}"
    before, after = {
        "items": ('{"results": null}', '{"items": []}'),
        "total": ('{"items": []}', '{"items": [], "total": 0}'),
    }[sid]
    data = CWD / "response.json"
    assert data.read_text() == before + "\n"
    data.write_text(after + "\n")
    git("add", "--", "response.json")
    git("commit", "-qm", f"Add {sid} to empty search response")
    assert git("status", "--porcelain") == ""
    record(sid, attempt=attempt, build=build, specification=task["specification"])
    return f"Committed {sid}"



def lifecycle(p):
    access = p["_meta"]["saktiTools"]
    binding = {"sessionId": SESSION, "binding": access["binding"]}
    n = 900
    def request(method, params, denied=False):
        nonlocal n
        n += 1
        send(id=n, method=method, params=params)
        reply = json.loads(sys.stdin.readline())
        assert reply["id"] == n
        if denied:
            assert reply["error"]["code"] == -32602
        else:
            return reply["result"]
    def call(name, args, denied=False):
        return request(access["call"], dict(binding, name=name, arguments=args), denied)
    request(access["list"], dict(binding, sessionId="other"), True)
    request(access["list"], dict(binding, binding="other"), True)
    listed = request(access["list"], binding)
    names = {t["name"] for t in listed["tools"]}
    call("complete_task", {"report":"should not run"}, True)
    call("tool_call", {"name":"request_build_approval","arguments":{"revision":1}}, True)
    return names, call


def adjust(text, p):
    names, call = lifecycle(p)
    tool = "propose_leader_adjustment"
    assert names == {tool}
    assert "propose_leader_adjustment" in text
    project, = json.JSONDecoder().raw_decode(text.split("\nProjects: ", 1)[1])[0]
    project = project["project_id"]
    src = "alpha" if MODE == "adjust-build" else "items"
    dst = "corrected" if MODE == "adjust-build" else "total"
    deps = ["beta"] if MODE == "adjust-build" else [src]
    slice_ = {"id": dst, "project_id":project, "title":"Correction",
              "objective":"Implement the requested correction within the pinned spec.",
              "depends_on":deps}
    args = {"affected_slice_ids":[src], "explanation":"Follow the human's correction.",
            "outcome":{"kind":"supplemental", "slices":[slice_]}}
    if MODE == "adjust-approval":
        args["outcome"] = {"kind":"approval_required"}
    else:
        unsafe = dict(args, outcome={"kind":"supplemental",
                      "slices":[dict(slice_, depends_on=[dst])]})
        assert call(tool, unsafe)["error"] == "invalid_adjustment_graph"
        foreign = dict(args, outcome={"kind":"supplemental",
                       "slices":[dict(slice_, project_id="foreign")]})
        assert call(tool, foreign)["error"] == "invalid_adjustment_graph"
    assert call(tool, dict(args, build_id="other"))["error"] == "invalid_adjustment"
    receipt = call(tool, args)
    expected = {"adjust-build":"holding", "adjust-verify":"applied",
                "adjust-approval":"approval_required"}[MODE]
    assert receipt["state"] == expected, receipt
    replay = call(tool, args)
    assert replay["operation_id"] == receipt["operation_id"]
    conflict = call(tool, dict(args, explanation="A different adjustment."))
    assert conflict["error"] == "idempotency_conflict"
    record("adjustment", receipt=receipt, replay=replay)
    return "I received the Host adjustment receipt."


def coordinate(p):
    names, call = lifecycle(p)
    assert names == {"tool_search","tool_call","explore","delegate_subagent","orchestration_status","message_worker","manage_work_slice","manage_script"}
    scripts = call("manage_script", {"action": "status"})
    assert len(scripts["projects"]) == 1 and scripts["runs"] == []
    status = call("orchestration_status", {})
    item, = status["slices"]
    assert item["id"] == "items" and not item["retired"] and item["worker_state"] == "running"
    message = {"slice_id":"items","text":"Please add a fixture."}
    call("message_worker", dict(message,attempt_id=item["attempt"]["attempt_id"]), True)
    call("manage_work_slice", {"slice_id":"items","action":"cancel","subtasks":[]}, True)
    call("manage_work_slice", {"slice_id":"items","action":"split"}, True)
    receipt = call("message_worker", message)
    assert receipt["queued"] and not receipt["delivered"]
    assert receipt == call("tool_call",{"name":"message_worker","arguments":message})
    record("leader-reply", status=status, receipt=receipt)
    return "Reply queued."


def propose(p, context, candidate):
    names, call = lifecycle(p)
    assert names == {"tool_search","tool_call","get_verify_findings","propose_repair_slices","report_scope_hold"}
    call("get_verify_findings", {"review_id":"other"}, True)
    findings = call("get_verify_findings", {})
    assert findings == {
        "review_id":context["input"]["review_id"], "round":1,
        "findings":context["findings"], "accepted_slices":[{
            "id":"items","project_id":candidate[0]["project_id"],"depends_on":[],
        }],
    }
    submit = "propose_repair_slices"
    call(submit, {"slices":candidate,"mission_id":"other"}, True)
    call(submit, {"slices":[dict(candidate[0], depends_on=["total"])]}, True)
    call(submit, {"slices":[dict(candidate[0], project_id="foreign")]}, True)
    call(submit, {"slices":[dict(candidate[0], extra="injected")]}, True)
    args = {"slices":candidate}
    if MODE != "missing":
        ack = call(submit, args)
        assert ack == {"pendingTurnCompletion":True,"requiresHumanApproval":False}
        assert ack == call("tool_call",{"name":submit,"arguments":args})
        assert call("get_verify_findings",{}) == findings
        if MODE == "conflict":
            call(submit, {"slices":[dict(candidate[0], objective="Substitute")]}, True)
    return "Repair staged."

def worker_message():
    # Exercise the actual Host MCP client from a contained shell-capable
    # Worker, not just a fake ACP extension. No secrets or data roots in argv.
    def invoke(body):
        reply = subprocess.run([os.environ["SAKTI_LIFECYCLE"]], input=json.dumps(body),
                               text=True, capture_output=True, timeout=8, check=True)
        return json.loads(reply.stdout)
    assert {t["name"] for t in invoke({})["tools"]} == {
        "message_leader","complete_task","update_todos","manage_script","tool_search","tool_call"
    }
    pending = {"name":"message_leader","arguments":{"kind":"question","text":"Add a fixture?"}}
    receipt = invoke(pending)
    assert receipt["queued"] and not receipt["delivered"]
    assert invoke({"name":"tool_call","arguments":pending}) == receipt
    assert invoke({"name":"update_todos","arguments":{"todos":[{"text":"Tests","done":False}]}})["updated"]


def readonly(text, p):
    assert "worktrees" not in CWD.parts and "workers" not in CWD.parts
    assert CWD.is_relative_to(ROOT / "data")
    if "You are the Mission Leader during delivery." in text:
        if MODE.startswith("adjust-") and "saktiTools" in p.get("_meta", {}):
            return adjust(text, p)
        return "This conversation has no adjustment authority."
    if "You are the Build Leader coordinating an approved Build." in text:
        return coordinate(p)
    if "You are Captain, the global planning" in text:
        access = p["_meta"]["saktiTools"]
        scope = {"sessionId": SESSION, "binding": access["binding"]}
        send(id=901, method=access["list"], params=scope)
        projects = json.loads(sys.stdin.readline())["result"]["projects"]
        projects.sort(key=lambda project: project["project_id"], reverse=True)
        args = {
            "brief": {"title": "Search", "objective": "Change the empty response.",
                      "constraints": [], "acceptance_criteria": ["Return items and total."],
                      "exploration_ids": []},
            "projects": [{"project_id": project["project_id"], "base_branch": "refs/heads/main"}
                         for project in projects],
            "leader_selection": None,
        }
        send(id=902, method=access["call"], params=dict(scope, name="create_mission", arguments=args))
        assert json.loads(sys.stdin.readline())["result"]["requiresHumanApproval"]
        record("plan")
        record("proposal")
        return "Update the empty search response."
    independent = "You are the independent Verify reviewer" in text
    assert STATE["model"] == ("small" if MODE == "independent" and independent else "large")
    if "You are the Mission Leader in Specify." in text:
        record("specify")
        return "Specify the empty result shape."
    if "You are the Build Leader planning the Work Slice graph." in text:
        context = json.loads(text.split("\nApproved context: ", 1)[1])
        project, = context["projects"]
        record("graph")
        if MODE == "adjust-build":
            return json.dumps({"slices": [{
                "id":lane, "project_id":project["project_id"], "title":lane,
                "objective":f"Add {lane}.txt", "depends_on":deps,
            } for lane, deps in [("alpha", []), ("gamma", ["alpha"]), ("beta", [])]]})
        if MODE == "shared":
            lanes = {"": ["alpha"], "second": ["beta", "gamma"]}
            # The first Mission uses the existing non-empty specification.
            key = "second" if context["specification"]["content"]["markdown"] == "second" else ""
            return json.dumps({"slices": [{
                "id": lane, "project_id": project["project_id"], "title": lane,
                "objective": f"Add {lane}.txt", "depends_on": [],
            } for lane in lanes[key]]})
        return json.dumps({"slices": [{
            "id": "items", "project_id": project["project_id"], "title": "Results array",
            "objective": "Represent empty results with an empty items array.", "depends_on": [],
        }]})
    if "Assess the recorded merge conflict" in text:
        context = json.loads(text.split("Evidence: ", 1)[1])
        assert context["conflict"]["paths"] == ["response.json"]
        assert context["project_id"] == context["review"]["projects"][0]["project_id"]
        record("repair", review=context["review"])
        return json.dumps({"candidate_commit": (ROOT / "candidate").read_text()})
    context = json.loads(text.split("\nHost context (JSON): ", 1)[1])
    assert CWD == ROOT / "data" / ("verify-" + context["run_id"])
    review = context["input"]
    project, = review["projects"]
    if independent:
        assert not list(CWD.iterdir())
        if MODE == "shared":
            second = context["specification"]["content"]["markdown"] == "second"
            expected = {"beta.txt", "gamma.txt"} if second else {"alpha.txt"}
            assert {c["path"] for c in context["evidence"][0]["changes"]} == expected
            record("shared-review", input=review)
            return json.dumps({"verdict": "passed", "summary": "The Mission changes are present."})
        n = review["round"]
        if MODE == "adjust-build":
            assert n == 2
            assert {c["path"] for c in context["evidence"][0]["changes"]} == {
                "beta.txt", "corrected.txt",
            }
            record("verify-2", input=review)
            return json.dumps({"verdict":"passed","summary":"Only the corrected graph landed."})
        assert n in (1, 2)
        base = context["evidence"][0]
        if MODE == "check":
            assert n == 2
            assert context["check_receipt"]["exit_code"] == 0
            assert context["check_receipt"]["checked_commit"] == project["mission_commit"]
            attachments = [base]
        elif MODE in ("adjust-verify", "adjust-approval"):
            attachments = [base] if len(context["evidence"]) == 1 else context["evidence"]
        else:
            base, target = context["evidence"]
            assert target["comparison_base"] != base["comparison_base"]
            attachments = [base, target]
        target = attachments[-1]
        assert target["comparison_base"] == project["target_commit"]
        for attachment in attachments:
            assert attachment["project_id"] == project["project_id"]
            assert attachment["mission_commit"] == project["mission_commit"]
            change, = attachment["changes"]
            assert change["path"] == "response.json"
            expected = '{"items": []}' if n == 1 else '{"items": [], "total": 0}'
            assert "+" + expected in change["patch"].splitlines()
        record(f"verify-{n}", input=review, specification=context["specification"],
               model=STATE["model"])
        if n == 1 and MODE.startswith("adjust-"):
            return json.dumps({"verdict":"passed","summary":"This old review cannot advance the adjusted Build."})
        if n == 1:
            return json.dumps({"verdict": "findings", "findings": [{
                "project_id": project["project_id"], "summary": "Missing total",
                "evidence": "response.json supplies items but not the required zero total.",
            }]})
        return json.dumps({"verdict": "passed", "summary": "The empty response includes both fields."})
    assert "You are the Leader planning corrective Work Slices" in text
    assert [d["id"] for d in context["accepted"]] == ["items"]
    assert context["direction"] is None and review["round"] == 1
    finding, = context["findings"]
    assert finding["project_id"] == project["project_id"]
    if MODE.startswith("check"):
        assert finding["summary"] == "Approved check verify.sh exited with status 17."
        assert project["mission_commit"] in finding["evidence"]
        assert "response.json is missing total" in finding["evidence"]
    else:
        assert finding["summary"] == "Missing total"
    candidate = [{"id":"total", "project_id":project["project_id"], "title":"Count",
                  "objective":"Add the missing zero total.", "depends_on":["items"]}]
    if MODE == "check-live":
        candidate[0]["worker"] = {
            "agent_id": "pi", "model": (ROOT / "pi-model").read_text(),
            "options": {"thought_level": "off"},
        }
        candidate[0]["objective"] = (
            'Set response.json to exactly {"items": [], "total": 0} with a trailing newline. '
            'In a single bash call, write the file using printf, stage it, and commit it on '
            'the current branch with per-command Git identity. Then report the result in '
            'one short final sentence.'
        )
    result = propose(p, context, candidate) if MODE else json.dumps(candidate)
    record("rework", input=review, findings=context["findings"], specification=context["specification"],
           mode=MODE, model=STATE["model"])
    # A fully valid textual answer must not rescue a negotiated failed turn.
    return json.dumps(candidate) if MODE in ("cancel","conflict","missing") else result


def options():
    return [dict(id=k, category=k, type="select", currentValue=STATE[k],
                 options=[dict(value=v, name=v) for v in values])
            for k, values in (("model", ["small", "large"]), ("mode", ["ask", "auto-approve"]))
            if k == "model" or WORKER]


def run():
    assert os.environ["VIBE_ENABLE_CONNECTORS"] == os.environ["VIBE_ENABLE_MCP"] == "false"
    if WORKER:
        assert HOME.parent == ROOT / "data/harnesses/worker-homes"
        assert "VIBE_DISABLED_TOOLS" not in os.environ and "VIBE_ENABLED_TOOLS" not in os.environ
    else:
        conf = tomllib.loads((HOME / "config.toml").read_text())
        assert conf["enabled_tools"] == ["re:^$"] and conf["disabled_tools"] == ["*"]
        assert not conf["enable_connectors"] and not conf["enable_mcp"]
        assert json.loads(os.environ["VIBE_ENABLED_TOOLS"]) == ["re:^$"]
        assert json.loads(os.environ["VIBE_DISABLED_TOOLS"]) == ["*"]
    for line in sys.stdin:
        msg = json.loads(line)
        method, p = msg["method"], msg.get("params", {})
        if method == "initialize":
            assert p["clientCapabilities"] == {}
            result = dict(protocolVersion=1,
                          agentInfo=dict(name="@mistralai/mistral-vibe", version="3.2.1"))
            if not WORKER:
                result["agentCapabilities"] = {"_meta":{"saktiTools":1,"saktiVerifySnapshot":1}}
        elif method == "_auth/status":
            result = dict(authenticated=True, configError=None)
        elif method == "session/new":
            assert p == dict(cwd=str(CWD), mcpServers=[])
            if MODE == "shared" and WORKER and not (ROOT / "reached-alpha-start").exists():
                record("alpha-start")
            result = dict(sessionId=SESSION, configOptions=options())
        elif method == "session/set_config_option":
            assert p["sessionId"] == SESSION and (WORKER or p["configId"] == "model")
            STATE[p["configId"]] = p["value"]
            result = dict(configOptions=options())
        elif method == "session/prompt":
            assert p["sessionId"] == SESSION
            text = p["prompt"][0]["text"]
            if WORKER and MODE == "build":
                worker_message()
            answer = implement(text) if WORKER else readonly(text,p)
            if not WORKER:
                if "You are the Build Leader planning the Work Slice graph." in text:
                    _, call = lifecycle(p)
                    assert call("submit_work_slice_graph", json.loads(answer))["pendingTurnCompletion"]
                    answer = "I submitted the Build graph."
                elif "You are the independent Verify reviewer" in text:
                    verdict = json.loads(answer)
                    if MODE == "adjust-verify" and verdict.get("summary", "").startswith("This old review"):
                        access = p["_meta"]["saktiTools"]
                        send(id=903, method=access["call"], params={
                            "sessionId": SESSION, "binding": access["binding"],
                            "name": "submit_review_verdict", "arguments": verdict,
                        })
                        assert json.loads(sys.stdin.readline())["error"]["code"] == -32602
                        answer = "The reviewed candidate is stale."
                    else:
                        _, call = lifecycle(p)
                        assert call("submit_review_verdict", verdict)["pendingTurnCompletion"]
                        answer = "I submitted the result for the pinned candidate."
                elif ("You are the Leader planning corrective Work Slices" in text
                      and answer.startswith("[") and MODE not in ("cancel", "conflict", "missing")):
                    _, call = lifecycle(p)
                    assert call("propose_repair_slices", {"slices": json.loads(answer)})["pendingTurnCompletion"]
                    answer = "I proposed the repairs."
                elif "Assess the recorded merge conflict" in text:
                    _, call = lifecycle(p)
                    assert call("submit_merge_candidate", json.loads(answer))["pendingTurnCompletion"]
                    answer = "I submitted the evidence-backed candidate."
            send(method="session/update", params=dict(sessionId=SESSION, update=dict(
                sessionUpdate="agent_message_chunk", content=dict(type="text", text=answer))))
            cancelled = MODE=="cancel" and "You are the Leader planning corrective Work Slices" in text
            result = dict(stopReason="cancelled" if cancelled else "end_turn")
        elif method == "session/cancel":
            break
        else:
            raise AssertionError(method)
        send(id=msg["id"], result=result)


try:
    run()
except Exception:
    with (ROOT / "calls").open("a") as out:
        traceback.print_exc(limit=4, file=out)
    (ROOT / "peer-failed").touch()
    raise
