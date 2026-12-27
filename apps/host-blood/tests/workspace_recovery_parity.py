"""Compare workspace recovery receipts across Rust HTTP and Blood Iroh."""
import json
import sqlite3
import sys
import tempfile
from pathlib import Path
from uuid import UUID

from projects_parity import DB_FILE, RustHost, envelope, iroh_host, sqlite_snapshot


DISCOVERY = "/v1/workspace/recovery"
RESUME = f"{DISCOVERY}/resume-all"


def identity(number):
    return str(UUID(int=number, version=4))


def seed(database):
    project, mission, attempt = map(identity, (1, 2, 3))
    document = {
        "branch": "main",
        "attempt": attempt,
        "state": "failed",
        "restart_interrupted": True,
    }
    with sqlite3.connect(database) as db:
        db.execute(
            "INSERT INTO projects VALUES (?, ?, ?, ?)",
            (project, "Recovery project", "/unused/recovery", "/unused/recovery/.git"),
        )
        db.execute(
            "INSERT INTO onboarding_missions(mission_id, project_id) VALUES (?, ?)",
            (mission, project),
        )
        db.execute("INSERT INTO project_onboarding VALUES (?, ?)", (project, json.dumps(document)))
    return {"scope": "onboarding", "mission_id": mission, "attempt_id": attempt}


def scenarios(call, request, changed):
    return (
        call(envelope("GET", DISCOVERY)),
        call(envelope("POST", RESUME, request)),
        call(envelope("POST", RESUME, changed)),
    )


def run(host_binary, probe, library, workdir):
    reference_dir = workdir / "rust"
    with RustHost(host_binary, reference_dir):
        pass
    target = seed(reference_dir / DB_FILE)
    stale = {"scope": "leader", "mission_id": identity(4), "attempt_id": identity(5)}
    request = {"request_id": identity(6), "items": [stale, target]}
    changed = {**request, "items": [target]}
    blood = sqlite_snapshot(reference_dir / DB_FILE, workdir / "blood" / DB_FILE)
    blood_env = {"SAKTI_BLOOD_PLAN_DB": str(blood), "SAKTI_BLOOD_DATA_DIR": str(blood.parent)}

    with RustHost(host_binary, reference_dir) as reference:
        expected = scenarios(reference.call, request, changed)
    assert [status for status, _ in expected] == [200, 200, 409], expected
    assert expected[0][1]["items"][0]["attempt_id"] == target["attempt_id"], expected
    assert [item["outcome"] for item in expected[1][1]["results"]] == ["blocked", "stale"], expected

    with iroh_host(probe, library, blood, plan_env=blood_env) as (request_iroh, _):
        def call(exchange):
            reply = request_iroh(json.dumps(exchange).encode())
            return reply["status"], reply["body"]

        assert scenarios(call, request, changed) == expected

    with iroh_host(probe, library, blood, plan_env=blood_env) as (request_iroh, _):
        replay = {**request, "items": list(reversed(request["items"]))}
        reply = request_iroh(json.dumps(envelope("POST", RESUME, replay)).encode())
        assert (reply["status"], reply["body"]) == expected[1], reply


if __name__ == "__main__":
    binaries = [Path(argument).resolve() for argument in sys.argv[1:]]
    if len(binaries) != 3:
        raise SystemExit("usage: workspace_recovery_parity.py RUST_HOST IROH_PROBE BLOOD_LIBRARY")
    with tempfile.TemporaryDirectory(prefix="sakti-workspace-recovery-") as directory:
        run(*binaries, Path(directory))
    print("Workspace recovery HTTP/Iroh parity passed")
