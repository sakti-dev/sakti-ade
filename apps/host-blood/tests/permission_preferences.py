"""Compare Plan composer preference behavior over Rust HTTP and Blood Iroh."""

import json
import sqlite3
import sys
import uuid
from pathlib import Path
from tempfile import TemporaryDirectory

from projects_parity import DB_FILE, RustHost, copy_store, envelope, iroh_host


def run(host, probe, library, root, *, plan_only=False):
    route = "/v1/plan/permission-mode"
    initial = {"permission_mode": "accept_edits"}
    changed = {"permission_mode": "ask_for_approval"}
    invalid = {"permission_mode": "full_access", "unexpected": True}
    with RustHost(host, root / "baseline") as reference:
        assert reference.call(envelope("GET", route)) == (200, initial)
        assert reference.call(envelope("PUT", route, invalid)) == (400, {"code": "invalid_request"})
        assert reference.call(envelope("PUT", route, changed)) == (200, changed)
        assert reference.call(envelope("GET", route)) == (200, changed)
        assert reference.call(envelope("PUT", route, initial)) == (200, initial)

    database = copy_store(root / "baseline", root / "blood") / DB_FILE
    env = {"SAKTI_BLOOD_PLAN_DB": str(database)}
    first_mission, second_mission = (str(uuid.uuid4()) for _ in range(2))
    with sqlite3.connect(database) as db:
        for mission in (first_mission, second_mission):
            db.execute("INSERT INTO mission_proposals(proposal_id,origin_id,current_revision) VALUES(?,?,1)",
                       (mission, str(uuid.uuid4())))
            db.execute("INSERT INTO mission_revisions VALUES(?,1,'{}','{}')", (mission,))
            db.execute("INSERT INTO mission_approvals(mission_id,proposal_id,revision,conversation_id,brief_json,selection_json) "
                       "VALUES(?,?,1,?,'{}','{}')", (mission, mission, str(uuid.uuid4())))

    def send(call, method, body=None, *, path=route):
        reply = call(json.dumps(envelope(method, path, body)).encode())
        return reply["status"], reply["body"]

    with iroh_host(probe, library, database, plan_env=env) as (call, _):
        assert send(call, "GET") == (200, initial)
        assert send(call, "PUT", invalid) == (400, {"code": "invalid_request"})
        assert send(call, "GET") == (200, initial)
        assert send(call, "PUT", changed) == (200, changed)
        assert send(call, "PUT", changed) == (200, changed)
    with iroh_host(probe, library, database, plan_env=env) as (call, _):
        assert send(call, "GET") == (200, changed)
        if plan_only:
            print("Plan permission Iroh passed: Rust default, strict input, and persistence after restart")
            return
        mission_route = f"/v1/missions/{first_mission}/permission-mode"
        assert send(call, "PUT", invalid, path=mission_route) == (400, {"code": "invalid_request"})
        assert send(call, "PUT", initial, path=mission_route) == (200, initial)
        assert send(call, "PUT", initial, path=mission_route) == (200, initial)
        missing = f"/v1/missions/{uuid.uuid4()}/permission-mode"
        assert send(call, "PUT", changed, path=missing) == (404, {"code": "mission_not_found"})
        assert send(call, "GET") == (200, changed)
    with sqlite3.connect(database) as db:
        assert db.execute("SELECT mode FROM mission_permission_overrides WHERE mission_id=?", (first_mission,)).fetchall() == [("accept_edits",)]
        assert db.execute("SELECT mode FROM mission_permission_overrides WHERE mission_id=?", (second_mission,)).fetchall() == []
    print("Permission preferences Iroh passed: Rust Plan default, strict input, persistent writes and Mission scope")


if __name__ == "__main__":
    args = sys.argv[1:]
    plan_only = args[:1] == ["--plan-only"]
    if plan_only:
        args = args[1:]
    if len(args) != 3:
        raise SystemExit("usage: permission_preferences.py [--plan-only] HOST_BINARY PROBE_BINARY LIBHOST_BLOOD_SO")
    with TemporaryDirectory(prefix="sakti-permission-preferences-") as directory:
        run(*(Path(value).resolve() for value in args), Path(directory), plan_only=plan_only)
