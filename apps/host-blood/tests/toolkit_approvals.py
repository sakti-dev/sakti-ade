"""Exercise persisted Code Mode approval decisions through Iroh."""

import json
import sqlite3
import struct
import subprocess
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


def seed_interrupted_bash_output(database):
    directory = database.parent / "codemode-artifacts"
    directory.mkdir(mode=0o700, exist_ok=True)
    output_id = "run-0123456789ab"
    spool = directory / f"{output_id}.bashlog"
    spool.touch(mode=0o600, exist_ok=False)
    committed = b"captured output\n"
    spool.write_bytes(committed + b"uncommitted tail")
    replacement_id = "run-0123456789ad"
    replacement = directory / f"{replacement_id}.bashlog"
    replacement.touch(mode=0o600, exist_ok=False)
    replacement.write_bytes(b"replacement bytes are kept")
    metadata = spool.stat()
    identity = struct.pack("<QQ", metadata.st_dev, metadata.st_ino)
    birth = subprocess.check_output(["stat", "-c", "%w", spool], text=True).strip()
    if birth != "-":
        timestamp = subprocess.check_output(["date", "-d", birth, "+%s.%N"], text=True).strip()
        seconds, nanos = map(int, timestamp.split("."))
        identity += struct.pack("<QI", seconds, nanos)
    with sqlite3.connect(database) as db:
        sql = (
            """INSERT INTO codemode_bash_output
               (id,scope,conversation_id,turn_id,script_id,ordinal,project_id,root_path,cwd_path,
                root_identity,cwd_identity,file_identity,command,state,total_bytes,started_ms)
               VALUES (?,'worker','chat','bash-turn','bash-script',?,'fixture',X'01',X'01',
                       X'01',X'01',?,'printf fixture','writing',?,1)"""
        )
        db.execute(sql, (output_id, 1, identity, len(committed)))
        db.execute(sql, ("run-0123456789ac", 2, identity, len(committed)))
        db.execute(sql, (replacement_id, 3, identity, len(committed)))
    return output_id, spool, committed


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
        output_id, spool, committed = seed_interrupted_bash_output(database)
    with iroh_host(probe, library, database, plan_env=env) as (call, _):
        assert decide(call, stale, "approve_once") == {"status": 409, "body": {"code": "conflict"}}
        with sqlite3.connect(database) as db:
            assert db.execute("SELECT active FROM blood_codemode_approval_leases WHERE lease_id=?", (lease,)).fetchone() == (0,)
            assert db.execute("SELECT status FROM codemode_pending_approvals WHERE approval_id=?", (stale,)).fetchone() == ("interrupted",)
            assert db.execute("SELECT paused_line FROM codemode_runs WHERE script_id=?", (script,)).fetchone() == (None,)
            assert db.execute("SELECT status FROM codemode_pending_approvals WHERE approval_id=?", (inherited,)).fetchone() == ("pending",)
            assert db.execute("SELECT paused_line FROM codemode_runs WHERE script_id=?", (inherited_script,)).fetchone() == (1,)
            receipt = db.execute(
                "SELECT state,total_bytes,truncated FROM codemode_bash_output WHERE id=?", (output_id,)
            ).fetchone()
            assert receipt == ("interrupted", len(committed), 1), receipt
            assert db.execute("SELECT 1 FROM codemode_bash_output WHERE id='run-0123456789ac'").fetchone() is None
            assert db.execute("SELECT 1 FROM codemode_bash_output WHERE id='run-0123456789ad'").fetchone() is None
        assert spool.read_bytes() == committed
        assert spool.with_name("run-0123456789ad.bashlog").read_bytes() == b"replacement bytes are kept"
    print("Code Mode approval Iroh passed: decision, duplicate refusal, and startup lease retirement")
    print("Bash output Iroh restart passed: interrupted receipt and committed bytes recovered")


if __name__ == "__main__":
    if len(sys.argv) != 4:
        raise SystemExit("usage: toolkit_approvals.py HOST_BINARY PROBE_BINARY LIBHOST_BLOOD_SO")
    with TemporaryDirectory(prefix="sakti-toolkit-approvals-") as directory:
        run(*(Path(arg).resolve() for arg in sys.argv[1:]), Path(directory))
