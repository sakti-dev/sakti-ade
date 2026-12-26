"""Exercise Mission command and revision endpoints on a disposable delivery."""

import json
import sys
import time
import uuid
from pathlib import Path
from tempfile import TemporaryDirectory

from host_inspection import get
from plan_to_delivery import check_plan_to_delivery
from projects_parity import DB_FILE, RustHost, copy_store, envelope


def send(call, method, path, body, status):
    reply = call(json.dumps(envelope(method, path, body)).encode())
    assert reply["status"] == status, (method, path, reply)
    return reply["body"]


def revise_proposal(call, bases):
    origin = str(uuid.uuid4())
    send(call, "POST", "/v1/plan/turns", {
        "request_id": origin, "text": "Plan both Projects", "project_ids": list(bases),
    }, 202)
    deadline = time.monotonic() + 20
    while True:
        reply = call(json.dumps(envelope("GET", "/v1/plan")).encode())
        if reply["status"] == 200:
            turn = next((row for row in reply["body"]["turns"] if row["request_id"] == origin), None)
            if turn and turn["status"] == "completed":
                break
            assert not turn or turn["status"] in ("queued", "running"), turn
        else:
            assert reply == {"status": 503, "body": {"code": "store_unavailable"}}, reply
        assert time.monotonic() < deadline, reply
        time.sleep(0.05)

    collection = "/v1/mission-proposals"
    draft = {
        "brief": {"title": "Review tool coverage", "objective": "Add scoped evidence.",
                  "constraints": ["Use disposable data."],
                  "acceptance_criteria": ["Preserve Git pins."], "exploration_ids": []},
        "projects": [{"project_id": project, "base_branch": "refs/heads/main"} for project in bases],
        "leader_selection": None,
    }
    create = {"request_id": str(uuid.uuid4()), "origin_request_id": origin, "input": draft}
    proposal = send(call, "POST", collection, create, 201)
    assert send(call, "POST", collection, create, 200) == proposal
    pins = {row["project_id"]: row["base_commit"] for row in proposal["projects"]}
    assert pins.keys() == bases.keys(), pins
    assert all(len(pin) in (40, 64) and pin != bases[project]
               for project, pin in pins.items()), pins
    path = f"{collection}/{proposal['proposal_id']}"
    revised_input = {**draft, "brief": {**draft["brief"], "title": "Review scoped tools"}}
    revision = {"request_id": str(uuid.uuid4()), "expected_revision": 1, "input": revised_input}
    revised = send(call, "PUT", path, revision, 200)
    assert revised["revision"] == 2 and revised["brief"] == revised_input["brief"], revised
    assert send(call, "PUT", path, revision, 200) == revised
    assert get(call, path) == revised
    assert get(call, f"{collection}?origin_request_id={origin}") == {
        "proposals": [revised], "next_cursor": None,
    }
    send(call, "PUT", path, {**revision, "request_id": str(uuid.uuid4())}, 409)


def review_before_build(call, mission, approved, bases):
    prefix = f"/v1/missions/{mission['mission_id']}"
    revision_path = f"{prefix}/specification/revisions/{approved['revision']}"
    revision = get(call, revision_path)
    assert revision["revision"] == approved["revision"], revision
    assert get(call, f"{revision_path}/references")["references"] == []
    get(call, f"{prefix}/specification/revisions/0", 400)
    get(call, f"{prefix}/specification/revisions/99", 404)

    preview = get(call, f"{prefix}/build-preview")
    assert preview["mission_id"] == mission["mission_id"], preview
    assert preview["specification"]["revision"] == approved["revision"], preview
    assert {row["project_id"]: row["base_commit"] for row in preview["projects"]} == bases, preview
    changes = get(call, f"{prefix}/specification/changes")
    assert changes == {"changes": [], "specify_commits": {}}, changes


def review_after_restart(call, mission, proposal, graph, slices):
    prefix = f"/v1/missions/{mission['mission_id']}"
    assert get(call, f"{prefix}/specification/revisions/1")["revision"] == 1
    assert get(call, f"{prefix}/specification/revisions/1/references")["references"] == []
    assert get(call, f"{prefix}/specification/changes", 409) == {"code": "build_in_progress"}
    attempt = slices[0]["slice"]["attempt_id"]
    retry = f"{prefix}/worker-integrations/{attempt}/retry"
    body = send(call, "POST", retry, {"request_id": str(uuid.uuid4())}, 409)
    assert body == {"code": "stale_state"}, body
    revise_proposal(call, {row["project_id"]: row["base_commit"] for row in graph["projects"]})


def run(host, probe, library, root):
    with RustHost(host, root / "baseline"):
        pass
    database = copy_store(root / "baseline", root / "delivery") / DB_FILE
    home = root / "home"
    home.mkdir()
    check_plan_to_delivery(probe, library, database, home,
                           before_build=review_before_build, inspection=review_after_restart)
    print("Mission commands Iroh passed: proposal revision, Specification history, Build preview, and stale integration retry")


if __name__ == "__main__":
    if len(sys.argv) != 4:
        raise SystemExit("usage: mission_commands.py HOST_BINARY PROBE_BINARY LIBHOST_BLOOD_SO")
    with TemporaryDirectory(prefix="sakti-mission-commands-") as directory:
        run(*(Path(arg).resolve() for arg in sys.argv[1:]), Path(directory))
