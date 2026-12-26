"""Compare Mission Explore Report attachment over Rust HTTP and Blood Iroh."""

import json
import sqlite3
import sys
from pathlib import Path
from tempfile import TemporaryDirectory
from uuid import uuid4

from projects_parity import DB_FILE, RustHost, envelope, iroh_host, sqlite_snapshot


def seed(database):
    mission, project = str(uuid4()), str(uuid4())
    brief = dict(title="Explore", objective="Keep evidence", constraints=[],
                 acceptance_criteria=["Pin the report"], exploration_ids=[])
    selection = dict(configuration=dict(agent_id="vibe", model=None, options={}), profile_id=None)
    pinned_project = dict(project_id=project, name="Fixture", base_branch="refs/heads/main", base_commit="a" * 40)
    workers = [(str(uuid4()), str(uuid4())) for _ in range(10)]
    with sqlite3.connect(database) as db:
        db.execute("PRAGMA foreign_keys=ON")
        db.execute("INSERT INTO mission_proposals(proposal_id,origin_id,current_revision) VALUES(?,?,1)",
                   (mission, str(uuid4())))
        db.execute("INSERT INTO mission_revisions VALUES(?,1,'{}','{}')", (mission,))
        db.execute(
            "INSERT INTO mission_approvals(mission_id,proposal_id,revision,conversation_id,brief_json,selection_json) "
            "VALUES(?,?,1,?,?,?)",
            (mission, mission, str(uuid4()), json.dumps(brief), json.dumps(selection)),
        )
        db.execute("INSERT INTO mission_members VALUES(?,0,?,?)", (mission, project, json.dumps(pinned_project)))
        db.execute("INSERT INTO mission_attempts(attempt_id,mission_id,state) VALUES(?,?,'completed')",
                   (str(uuid4()), mission))
        for index, (worker, attempt) in enumerate(workers):
            mount = str(uuid4()) if index == 9 else project
            db.execute(
                "INSERT INTO subagent_runs(id,parent_scope,parent_id,preset,arguments,title,task,status,started_ms) "
                "VALUES(?,'plan',?,'explore','{}','Explore','Find evidence','completed',0)",
                (worker, str(uuid4())),
            )
            db.execute(
                "INSERT INTO subagent_assignments(child_id,current_attempt,parent_conversation,parent_stamp,"
                "assignment_stamp,policy_stamp,selection_json,mounts) VALUES(?,?,'captain','','','','{}',?)",
                (worker, attempt, json.dumps([{"project_id": mount}])),
            )
            db.execute(
                "INSERT INTO subagent_attempts(attempt_id,child_id,state,final_report) VALUES(?,?,'completed','Report')",
                (attempt, worker),
            )
    return mission, workers


def exercise(call, mission, workers):
    route = f"/v1/missions/{mission}/explore-reports"
    assert call(envelope("POST", route, {"worker_id": "invalid"})) == (400, {"code": "invalid_request"})
    unknown = f"/v1/missions/{uuid4()}/explore-reports"
    assert call(envelope("POST", unknown, {"worker_id": workers[0][0]})) == (404, {"code": "mission_not_found"})
    assert call(envelope("POST", route, {"worker_id": workers[9][0]})) == (
        422, {"code": "explore_report_unavailable"}
    )
    for worker, attempt in workers[:8]:
        request = envelope("POST", route, {"worker_id": worker})
        result = (200, {"worker_id": worker, "attempt_id": attempt})
        assert call(request) == result
        assert call(request) == result
    assert call(envelope("POST", route, {"worker_id": workers[8][0]})) == (422, {"code": "explore_report_limit"})


def run(host, probe, library, root):
    baseline = root / "rust"
    with RustHost(host, baseline):
        pass
    rust_db = baseline / DB_FILE
    mission, workers = seed(rust_db)
    blood_db = sqlite_snapshot(rust_db, root / "blood" / DB_FILE)
    configure = {"SAKTI_BLOOD_PLAN_DB": str(blood_db)}

    def iroh_reply(call, request):
        reply = call(json.dumps(request).encode())
        return reply["status"], reply["body"]

    with RustHost(host, baseline) as rust:
        exercise(rust.call, mission, workers)
    with iroh_host(probe, library, blood_db, plan_env=configure) as (call, _):
        exercise(lambda request: iroh_reply(call, request), mission, workers)

    worker, original = workers[0]
    replacement = str(uuid4())
    for path in (rust_db, blood_db):
        with sqlite3.connect(path) as db:
            pins = set(db.execute("SELECT worker_id,attempt_id FROM mission_explore_reports"))
            assert pins == set(workers[:8]), (path, pins)
            db.execute(
                "INSERT INTO subagent_attempts(attempt_id,child_id,prior,state,final_report) "
                "VALUES(?,?,?,'completed','Later report')", (replacement, worker, original),
            )
            db.execute("UPDATE subagent_assignments SET current_attempt=? WHERE child_id=?", (replacement, worker))
    request = envelope("POST", f"/v1/missions/{mission}/explore-reports", {"worker_id": worker})
    expected = (200, {"worker_id": worker, "attempt_id": original})
    with RustHost(host, baseline) as rust:
        reply = rust.call(request)
        assert reply == expected, (reply, expected, replacement)
    with iroh_host(probe, library, blood_db, plan_env=configure) as (call, _):
        reply = iroh_reply(call, request)
        assert reply == expected, (reply, expected)
    with sqlite3.connect(blood_db) as db:
        assert set(db.execute("SELECT worker_id,attempt_id FROM mission_explore_reports")) == set(workers[:8])


if __name__ == "__main__":
    if len(sys.argv) != 4:
        raise SystemExit("usage: mission_explore_reports.py HOST_BINARY PROBE_BINARY LIBHOST_BLOOD_SO")
    with TemporaryDirectory(prefix="sakti-explore-reports-") as directory:
        run(*(Path(value).resolve() for value in sys.argv[1:]), Path(directory))
    print("Mission Explore Report parity passed over HTTP and Iroh")
