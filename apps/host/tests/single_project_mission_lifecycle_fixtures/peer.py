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
    task = json.loads(text[text.index("{"):])
    assert "worker_chat" not in task
    build, attempt = task["build"], task["attempt"]
    mid, aid, sid = build["mission_id"], attempt["attempt_id"], attempt["slice_id"]
    assert CWD == ROOT / "data" / "missions" / mid / "workers" / aid
    assert git("branch", "--show-current") == f"sakti/w/{mid}/{aid}"
    assert git("status", "--porcelain") == ""
    assert task["slice"]["id"] == sid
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


def readonly(text):
    assert "worktrees" not in CWD.parts and "workers" not in CWD.parts
    assert CWD.is_relative_to(ROOT / "data")
    if text.startswith("Answer the current Plan message"):
        record("plan")
        return "Update the empty search response."
    if text.startswith("Decide whether this completed Plan exchange"):
        project, = json.JSONDecoder().raw_decode(text.split("\nProjects: ", 1)[1])[0]
        record("proposal")
        return json.dumps({
            "brief": {"title": "Search", "objective": "Change the empty response.",
                      "constraints": [], "acceptance_criteria": ["Return items and total."],
                      "exploration_ids": []},
            "projects": [{"project_id": project["project_id"], "base_branch": project["base_branch"]}],
            "leader_selection": None,
        })
    assert STATE["model"] == "large"
    if text.startswith("You are this Mission's Leader in Specify"):
        record("specify")
        return "Specify the empty result shape."
    if text.startswith("You are the Mission Leader. Submit the Work Slice graph"):
        context = json.loads(text.split("\nApproved context: ", 1)[1])
        project, = context["projects"]
        record("graph")
        return json.dumps({"slices": [{
            "id": "items", "project_id": project["project_id"], "title": "Results array",
            "objective": "Represent empty results with an empty items array.", "depends_on": [],
        }]})
    if text.startswith("Assess the Mission merge conflict"):
        context = json.loads(text.split("Evidence: ", 1)[1])
        assert context["conflict"]["paths"] == ["response.json"]
        assert context["project_id"] == context["review"]["projects"][0]["project_id"]
        record("repair", review=context["review"])
        return json.dumps({"candidate_commit": (ROOT / "candidate").read_text()})
    context = json.loads(text.split("\nHost context (JSON): ", 1)[1])
    assert CWD == ROOT / "data" / ("verify-" + context["run_id"])
    review = context["input"]
    project, = review["projects"]
    if text.startswith("You are an independent read-only Mission reviewer"):
        n = review["round"]
        assert n in (1, 2)
        base, target = context["evidence"]
        assert target["comparison_base"] == project["target_commit"]
        assert target["comparison_base"] != base["comparison_base"]
        for attachment in (base, target):
            assert attachment["project_id"] == project["project_id"]
            assert attachment["mission_commit"] == project["mission_commit"]
            change, = attachment["changes"]
            assert change["path"] == "response.json"
            expected = '{"items": []}' if n == 1 else '{"items": [], "total": 0}'
            assert "+" + expected in change["patch"].splitlines()
        record(f"verify-{n}", input=review, specification=context["specification"])
        if n == 1:
            return json.dumps({"verdict": "findings", "findings": [{
                "project_id": project["project_id"], "summary": "Missing total",
                "evidence": "response.json supplies items but not the required zero total.",
            }]})
        return json.dumps({"verdict": "passed", "summary": "The empty response includes both fields."})
    assert text.startswith("You are the frozen Mission Leader. Plan supplemental work")
    assert [d["id"] for d in context["accepted"]] == ["items"]
    assert context["direction"] is None and review["round"] == 1
    finding, = context["findings"]
    assert finding["project_id"] == project["project_id"] and finding["summary"] == "Missing total"
    record("rework", input=review, findings=context["findings"], specification=context["specification"])
    return json.dumps([{"id": "total", "project_id": project["project_id"], "title": "Count",
                        "objective": "Add the missing zero total.", "depends_on": ["items"]}])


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
            answer = implement(text) if WORKER else readonly(text)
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
