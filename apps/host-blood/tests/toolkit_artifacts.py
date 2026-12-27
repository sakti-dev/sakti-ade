"""Check a Rust-layout Code Mode artifact through the public Iroh route."""

import sqlite3
import sys
from pathlib import Path
from tempfile import TemporaryDirectory

from host_inspection import get
from projects_parity import DB_FILE, RustHost, iroh_host


def run(host, probe, library, root):
    data = root / "data"
    data.mkdir(mode=0o700)
    with RustHost(host, data):
        pass

    database = data / DB_FILE
    contents = "a€水😀xyz".encode()
    artifacts = data / "codemode-artifacts"
    artifacts.mkdir(mode=0o700)
    (artifacts / "fixture.txt").write_bytes(contents)
    with sqlite3.connect(database) as db:
        db.execute(
            """INSERT INTO codemode_overflow_artifacts
               (artifact_id, scope, conversation_id, turn_id, script_id,
                relative_path, total_bytes, created_ms)
               VALUES ('fixture', 'worker', 'chat', 'turn', NULL, 'fixture.txt', ?, 0)""",
            (len(contents),),
        )
        for state in ("reserved", "running", "interrupted", "completed"):
            db.execute(
                """INSERT INTO assessment_sessions
                   (id, parent, kind, mission, seal, selection, cwd_identity, active)
                   VALUES (?, ?, 'worker', 'mission', 'seal', '{}', '1:1', ?)""",
                (state, f"parent-{state}", state),
            )
            db.execute(
                """INSERT INTO assessment_attempts (id, session, state, partial, submission)
                   VALUES (?, ?, ?, ?, ?)""",
                (state, state, state, "partial" if state == "running" else "",
                 '{"result":true}' if state == "completed" else None),
            )

    orphan = artifacts / "orphan.txt"
    staged = artifacts / ".abandoned.5.0.tmp"
    unrelated = artifacts / "notes.md"
    for leaf in (orphan, staged, unrelated):
        leaf.write_text("fixture")
        leaf.chmod(0o600)

    config = {
        "SAKTI_BLOOD_DATA_DIR": str(data),
        "SAKTI_BLOOD_PLAN_DB": str(database),
    }
    base = "/v1/codemode/artifacts"
    expected = {
        "artifact_id": "fixture", "content": "水", "offset_bytes": 4,
        "returned_bytes": 3, "total_bytes": len(contents), "truncated": True,
    }
    for _ in range(2):
        with iroh_host(probe, library, database, plan_env=config) as (call, _):
            assert not orphan.exists() and not staged.exists()
            assert unrelated.read_text() == "fixture"
            assert get(call, f"{base}/fixture?offset=2&limit=5") == expected
            assert get(call, f"{base}/missing", 404) == {"code": "artifact_not_found"}
            assert get(call, f"{base}/fixture?limit=1&limit=2", 400) == {"code": "invalid_request"}
            with sqlite3.connect(database) as db:
                recovered = db.execute(
                    "SELECT id, state, partial, submission FROM assessment_attempts ORDER BY id"
                ).fetchall()
            assert recovered == [
                ("completed", "completed", "", '{"result":true}'),
                ("interrupted", "interrupted", "", None),
                ("reserved", "unknown", "", None),
                ("running", "unknown", "partial", None),
            ], recovered

    (artifacts / "fixture.txt").unlink()
    outside = root / "outside.txt"
    outside.write_bytes(contents)
    (artifacts / "fixture.txt").symlink_to(outside)
    with iroh_host(probe, library, database, plan_env=config) as (call, _):
        assert get(call, f"{base}/fixture", 500) == {"code": "artifact_unavailable"}
    print("Code Mode Iroh passed: artifact readback and Assessment restart recovery")


if __name__ == "__main__":
    if len(sys.argv) != 4:
        raise SystemExit("usage: toolkit_artifacts.py HOST_BINARY PROBE_BINARY LIBHOST_BLOOD_SO")
    with TemporaryDirectory(prefix="sakti-toolkit-artifacts-") as directory:
        run(*(Path(arg).resolve() for arg in sys.argv[1:]), Path(directory))
