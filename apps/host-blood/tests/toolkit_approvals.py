"""Exercise persisted Code Mode approval decisions through Iroh."""

import json
import sqlite3
import sys
from pathlib import Path
from tempfile import TemporaryDirectory
from uuid import uuid4

from projects_parity import DB_FILE, RustHost, envelope, iroh_host


def seed(path):
    approval, lease, script, turn = [str(uuid4()) for _ in range(4)]
    with sqlite3.connect(path, timeout=5) as db:
        db.execute(
            """INSERT INTO codemode_runs
               (script_id,scope,conversation_id,turn_id,ordinal,code,line_count,status,paused_line,started_ms)
               VALUES (?,'worker','chat',?,1,'',1,'running',1,1)""",
            (script, turn),
        )
        db.execute(
            """INSERT INTO codemode_pending_approvals
               (approval_id,scope,conversation_id,turn_id,script_id,tool_name,title,summary,
                paused_line,current_mode,can_switch_mode,status,created_ms)
               VALUES (?,'worker','chat',?,?,'bash','Approve fixture','Fixture',1,
                       'ask_for_approval',0,'pending',1)""",
            (approval, turn, script),
        )
        db.execute(
            """INSERT INTO blood_codemode_approval_leases
               (lease_id,scope,conversation_id,turn_id,script_id,mission_id,mode,can_switch_mode,created_ms)
               VALUES (?,'worker','chat',?,?,'mission','ask_for_approval',0,1)""",
            (lease, turn, script),
        )
        db.execute(
            """INSERT INTO blood_codemode_approval_tickets
               (approval_id,lease_id,scope,conversation_id,turn_id,script_id,tool_name,action_json,
                issued_mode,can_approve_for_session,ordinal,created_ms)
               VALUES (?,?,'worker','chat',?,?,'bash','{}','ask_for_approval',0,1,1)""",
            (approval, lease, turn, script),
        )
    return approval, lease, script


def decide(call, approval, decision):
    path = f"/v1/codemode/approvals/{approval}"
    return call(json.dumps(envelope("POST", path, {"decision": decision})).encode())


def run(host, probe, library, root):
    with RustHost(host, root):
        pass
    database = root / DB_FILE
    env = {"SAKTI_BLOOD_DATA_DIR": str(root), "SAKTI_BLOOD_PLAN_DB": str(database)}
    with iroh_host(probe, library, database, plan_env=env) as (call, _):
        approval, _, _ = seed(database)
        accepted = decide(call, approval, "approve_once")
        assert accepted["status"] == 200 and accepted["body"]["status"] == "approved", accepted
        assert decide(call, approval, "deny") == {"status": 409, "body": {"code": "conflict"}}
        inherited, inherited_lease, inherited_script = seed(database)
        with sqlite3.connect(database) as db:
            db.execute("DELETE FROM blood_codemode_approval_tickets WHERE approval_id=?", (inherited,))
            db.execute("DELETE FROM blood_codemode_approval_leases WHERE lease_id=?", (inherited_lease,))
        assert decide(call, inherited, "approve_once") == {"status": 409, "body": {"code": "conflict"}}
        stale, lease, script = seed(database)
    with iroh_host(probe, library, database, plan_env=env) as (call, _):
        assert decide(call, stale, "approve_once") == {"status": 409, "body": {"code": "conflict"}}
        with sqlite3.connect(database) as db:
            assert db.execute("SELECT active FROM blood_codemode_approval_leases WHERE lease_id=?", (lease,)).fetchone() == (0,)
            assert db.execute("SELECT status FROM codemode_pending_approvals WHERE approval_id=?", (stale,)).fetchone() == ("interrupted",)
            assert db.execute("SELECT paused_line FROM codemode_runs WHERE script_id=?", (script,)).fetchone() == (None,)
            assert db.execute("SELECT status FROM codemode_pending_approvals WHERE approval_id=?", (inherited,)).fetchone() == ("pending",)
            assert db.execute("SELECT paused_line FROM codemode_runs WHERE script_id=?", (inherited_script,)).fetchone() == (1,)
    print("Code Mode approval Iroh passed: decision, duplicate refusal, and startup lease retirement")


if __name__ == "__main__":
    if len(sys.argv) != 4:
        raise SystemExit("usage: toolkit_approvals.py HOST_BINARY PROBE_BINARY LIBHOST_BLOOD_SO")
    with TemporaryDirectory(prefix="sakti-toolkit-approvals-") as directory:
        run(*(Path(arg).resolve() for arg in sys.argv[1:]), Path(directory))
