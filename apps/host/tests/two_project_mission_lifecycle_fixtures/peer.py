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
    assert_references(task)
    build, attempt = task["build"], task["attempt"]
    mid, aid, sid = build["mission_id"], attempt["attempt_id"], attempt["slice_id"]
    assert CWD == ROOT / "data" / "missions" / mid / "workers" / aid
    assert git("branch", "--show-current") == f"sakti/w/{mid}/{aid}"
    assert git("status", "--porcelain") == ""
    assert task["slice"]["id"] == sid
    if sid in {"publish", "consume"}:
        name = "response.json"
        assert (CWD / name).read_text() == '{"results": null}\n'
        (CWD / name).write_text('{"items": [], "total": 0}\n')
    else:
        assert sid in {"publish-proof", "consume-proof"}
        name = "compatibility.txt"
        assert not (CWD / name).exists()
        (CWD / name).write_text("items and total\n")
    git("add", "--", name)
    git("commit", "-qm", f"{sid} {name}")
    assert git("status", "--porcelain") == ""
    record(sid, attempt=attempt, build=build, specification=task["specification"])
    return f"Committed {sid}"


def assert_references(context):
    refs = context["references"]
    assert [ref["id"] for ref in refs] == ["response-0", "response-1"]
    assert {ref["source"]["path"] for ref in refs} == {
        "specs/search/response-contract.md", "docs/response-contract.md"
    }
    assert refs[0]["source"]["project_id"] != refs[1]["source"]["project_id"]
    for ref in refs:
        assert ref["purpose"] == "acceptance_criteria"
        assert ref["version"]["kind"] == "git"
        assert ref["text"] == "The empty search response has items [] and total 0.\n"


def readonly(text, p):
    assert "worktrees" not in CWD.parts and "workers" not in CWD.parts
    assert CWD.is_relative_to(ROOT / "data")
    if "You are Captain, the global planning" in text:
        access = p["_meta"]["saktiTools"]
        scope = {"sessionId": SESSION, "binding": access["binding"]}
        send(id=901, method=access["list"], params=scope)
        projects = json.loads(sys.stdin.readline())["result"]["projects"]
        projects.sort(key=lambda project: project["project_id"], reverse=True)
        args = {
            "brief": {"title": "Search", "objective": "Change both empty responses.",
                      "constraints": [], "acceptance_criteria": ["Both use items and total."],
                      "exploration_ids": []},
            "projects": [{"project_id": project["project_id"], "base_branch": "refs/heads/main"}
                         for project in projects],
            "leader_selection": None,
        }
        send(id=902, method=access["call"], params=dict(scope, name="create_mission", arguments=args))
        assert json.loads(sys.stdin.readline())["result"]["requiresHumanApproval"]
        record("plan")
        record("proposal")
        return "Change both sides of the empty search response."
    assert STATE["model"] == "large"
    if "You are the Mission Leader in Specify." in text:
        record("specify")
        return "Specify the same empty result for both Projects."
    if "You are the Build Leader planning the Work Slice graph." in text:
        context = json.loads(text.split("\nApproved context: ", 1)[1])
        assert_references(context)
        a, b = context["projects"]
        assert a["project_id"] < b["project_id"]
        record("graph")
        return json.dumps({"slices": [
            {"id": "publish", "project_id": a["project_id"], "title": "Producer",
             "objective": "Publish items and total for an empty search.", "depends_on": []},
            {"id": "consume", "project_id": b["project_id"], "title": "Consumer",
             "objective": "Match the new empty response.", "depends_on": ["publish"]},
        ]})
    if "Assess the recorded merge conflict" in text:
        context = json.loads(text.split("Evidence: ", 1)[1])
        assert context["conflict"]["paths"] == ["response.json"]
        assert context["project_id"] == context["review"]["projects"][1]["project_id"]
        record("repair", **context)
        return json.dumps({"candidate_commit": (ROOT / "candidate").read_text()})

    context = json.loads(text.split("\nHost context (JSON): ", 1)[1])
    assert CWD == ROOT / "data" / ("verify-" + context["run_id"])
    review = context["input"]
    a, b = review["projects"]
    if "You are the Leader planning corrective Work Slices" in text:
        assert review["round"] == 1
        assert [s["id"] for s in context["accepted"]] == ["publish", "consume"]
        findings = context["findings"]
        assert [f["project_id"] for f in findings] == [a["project_id"], b["project_id"]]
        record("rework", input=review, findings=findings)
        return json.dumps([
            {"id": "publish-proof", "project_id": a["project_id"], "title": "Publish proof",
             "objective": "Record the response shape in compatibility.txt.", "depends_on": ["publish"]},
            {"id": "consume-proof", "project_id": b["project_id"], "title": "Consume proof",
             "objective": "Record compatibility with the producer in compatibility.txt.",
             "depends_on": ["consume", "publish-proof"]},
        ])

    assert "You are the independent Verify reviewer" in text
    assert_references(context)
    assert review["round"] in (1, 2)
    repaired = review["round"] == 2
    first, base, target = context["evidence"]
    assert first["comparison_base"] == a["target_commit"]
    assert base["comparison_base"] != target["comparison_base"] == b["target_commit"]
    for pin, attachment in ((a, first), (b, base), (b, target)):
        for key in ("project_id", "mission_commit", "target_commit"):
            assert attachment[key] == pin[key]
        changes = {change["path"]: change["patch"] for change in attachment["changes"]}
        paths = {"response.json"}
        if repaired != (attachment is target):
            paths.add("compatibility.txt")
        assert set(changes) == paths
        assert '+{"items": [], "total": 0}' in changes["response.json"].splitlines()
        if repaired and attachment is not target:
            assert "+items and total" in changes["compatibility.txt"].splitlines()
        if not repaired and attachment is target:
            assert "-items and total" in changes["compatibility.txt"].splitlines()
    target_patch = next(c["patch"] for c in target["changes"] if c["path"] == "response.json")
    assert '-{"items":[],"total":0}' in target_patch.splitlines()
    record("verify-2" if repaired else "verify", input=review, specification=context["specification"],
           second_base=base["comparison_base"])
    if not repaired:
        return json.dumps({"verdict": "findings", "findings": [
            {"project_id": pin["project_id"], "summary": "Missing compatibility proof",
             "evidence": "compatibility.txt must record the shared response shape."}
            for pin in (a, b)
        ]})
    return json.dumps({"verdict": "passed", "summary": "Both contracts match."})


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
            result = dict(sessionId=SESSION, configOptions=options())
        elif method == "session/set_config_option":
            assert p["sessionId"] == SESSION and (WORKER or p["configId"] == "model")
            STATE[p["configId"]] = p["value"]
            result = dict(configOptions=options())
        elif method == "session/prompt":
            assert p["sessionId"] == SESSION
            text = p["prompt"][0]["text"]
            answer = implement(text) if WORKER else readonly(text,p)
            if not WORKER:
                if "You are the Build Leader planning the Work Slice graph." in text:
                    _, call = lifecycle(p)
                    assert call("submit_work_slice_graph", json.loads(answer))["pendingTurnCompletion"]
                    answer = "I submitted the Build graph."
                elif "You are the independent Verify reviewer" in text:
                    _, call = lifecycle(p)
                    assert call("submit_review_verdict", json.loads(answer))["pendingTurnCompletion"]
                    answer = "I submitted the result for the pinned candidate."
                elif "You are the Leader planning corrective Work Slices" in text and answer.startswith("["):
                    _, call = lifecycle(p)
                    assert call("propose_repair_slices", {"slices": json.loads(answer)})["pendingTurnCompletion"]
                    answer = "I proposed the repairs."
                elif "Assess the recorded merge conflict" in text:
                    _, call = lifecycle(p)
                    assert call("submit_merge_candidate", json.loads(answer))["pendingTurnCompletion"]
                    answer = "I submitted the evidence-backed candidate."
            send(method="session/update", params=dict(sessionId=SESSION, update=dict(
                sessionUpdate="agent_message_chunk", content=dict(type="text", text=answer))))
            result = dict(stopReason="end_turn")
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
