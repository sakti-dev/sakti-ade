"""Exercise fresh and adopted databases through the packaged Blood Host."""

import json
import sqlite3
import subprocess
import sys
import uuid
from pathlib import Path
from tempfile import TemporaryDirectory

from cutover_fixture import (
    adopt_copy,
    create_snapshot,
    main as cutover_main,
    restore_snapshot,
    snapshot_unchanged,
)
from plan_to_delivery import check_plan_to_delivery
from projects_parity import DB_FILE, RustHost, envelope, git, iroh_host, make_checkout, sqlite_snapshot


def delivery(package, database, home, *, adopted_project=None, toolkits=False):
    database.parent.mkdir(parents=True, exist_ok=True)
    home.mkdir()
    check_plan_to_delivery(
        package / "bin" / "sakti-iroh-spike",
        package / "lib" / "libhost_blood.so",
        database,
        home,
        packaged=package / "bin" / "sakti-host-blood",
        adopted_project=adopted_project,
        toolkits=toolkits,
    )


def run(package, rust_binary, root, previous_rust=None):
    fresh = root / "fresh" / DB_FILE
    assert not fresh.exists()
    delivery(package, fresh, root / "fresh-home", toolkits=True)
    assert fresh.is_file()
    print("Packaged bootstrap passed: empty DB, exclusive lock, Done, stable Iroh ID and cursor replay")

    rust_home = root / "rust-home"
    rust_home.mkdir()
    repo = make_checkout(rust_home, root / "rust-project", "retained project")
    original = root / "rust-original"
    snapshot_host = previous_rust or rust_binary
    with RustHost(snapshot_host, original) as rust:
        status, project = rust.call(envelope("POST", "/v1/projects", {"path": str(repo)}))
        assert status == 201, (status, project)
        contender = subprocess.run(
            [package / "bin" / "sakti-host-blood", "--data-dir", original],
            capture_output=True, text=True, timeout=10,
        )
        assert contender.returncode != 0 and "exclusively lock" in contender.stderr, contender
    adopted = sqlite_snapshot(original / DB_FILE, root / "adopted" / DB_FILE)
    delivery(package, adopted, root / "adopted-home", adopted_project=project["project_id"])
    # Restore the pre-cutover backup into a separate data directory. The Rust
    # and Blood background services do not share Mission execution state.
    restored = sqlite_snapshot(original / DB_FILE, root / "restored" / DB_FILE)
    with RustHost(snapshot_host, restored.parent) as rollback:
        status, projects = rollback.call(envelope("GET", "/v1/projects"))
        assert status == 200 and projects["projects"] == [project], projects
    with RustHost(rust_binary, restored.parent) as rust:
        status, projects = rust.call(envelope("GET", "/v1/projects"))
        assert status == 200 and projects["projects"] == [project], projects
    print("Packaged adoption passed: snapshot retained Project, reached Done, and restored backup reopened in Rust")


def check_active_cutover(package, rust, root):
    snapshot = root / "snapshot"
    create_snapshot(rust, snapshot)
    adopted = adopt_copy(snapshot, root / "adopted")
    database = Path(adopted["database"])
    mission = adopted["ids"]["mission_id"]
    build = adopted["ids"]["build_id"]
    project = adopted["ids"]["project_id"]
    prefix = f"/v1/missions/{mission}"

    def authorizations():
        with sqlite3.connect(f"{database.as_uri()}?mode=ro", uri=True) as conn:
            return conn.execute(
                "SELECT build_id, revision, state FROM build_authorizations WHERE mission_id=?",
                (mission,),
            ).fetchall()

    original_builds = authorizations()
    assert original_builds == [(build, 1, "ready")], original_builds
    control = root / "adopted" / "control"
    plan_env = {
        "SAKTI_BLOOD_VIBE_BIN": str(control / "vibe-acp"),
        "SAKTI_BLOOD_VIBE_CWD": str(adopted["workspace"]),
        "SAKTI_BLOOD_CODEMODE_HELPER": str(package / "lib" / "sakti-psychoscript-helper"),
    }
    with iroh_host(
        package / "bin" / "sakti-iroh-spike",
        package / "lib" / "libhost_blood.so",
        database,
        plan_env=plan_env,
        packaged=package / "bin" / "sakti-host-blood",
    ) as (call, _):
        def request(method, path, body=None):
            return call(json.dumps(envelope(method, path, body)).encode())

        projects = request("GET", "/v1/projects")
        assert projects["status"] == 200, projects
        rows = projects["body"]["projects"]
        assert len(rows) == 1 and rows[0]["project_id"] == project, rows
        assert rows[0]["root_path"] == adopted["project_root"], rows
        lifecycle = request("GET", f"{prefix}/lifecycle")
        assert lifecycle["status"] == 200, lifecycle
        assert lifecycle["body"]["build_id"] == build, lifecycle
        assert lifecycle["body"]["phase"] == "build", lifecycle
        assert lifecycle["body"]["blocker"] == "legacy_resume_unsupported", lifecycle
        refusal = request("POST", f"{prefix}/resume-all", {"request_id": str(uuid.uuid4())})
        assert refusal == {"status": 422, "body": {"code": "legacy_resume_unsupported"}}, refusal
        duplicate = request("POST", f"{prefix}/build", {
            "request_id": str(uuid.uuid4()), "revision": 1,
        })
        assert duplicate == {"status": 409, "body": {"code": "build_exists"}}, duplicate
    assert authorizations() == original_builds
    home = root / "adopted" / "control" / "home"
    for path, expected in (
        (adopted["project_root"], adopted["oids"]["project_head"]),
        (adopted["worktree"], adopted["oids"]["worktree_head"]),
    ):
        assert git(home, "rev-parse", "HEAD", cwd=Path(path)) == expected
    restored = restore_snapshot(snapshot, root / "restored", rust)
    assert restored["mission_id"] == mission and restored["build_id"] == build, restored
    snapshot_unchanged(snapshot)
    print("Active Build cutover passed: stable IDs, safe Blood refusal, unchanged Git heads, and Rust restore")


def main(arguments):
    if arguments and arguments[0] in ("create", "adopt", "restore"):
        return cutover_main(arguments)
    if len(arguments) == 3 and arguments[0] == "active":
        package, rust = (Path(argument).resolve() for argument in arguments[1:])
        with TemporaryDirectory(prefix="sakti-active-cutover-") as directory:
            check_active_cutover(package, rust, Path(directory))
        return
    if len(arguments) not in (2, 3):
        raise SystemExit(
            "usage: packaged_bootstrap.py NIX_PACKAGE RUST_HOST_BINARY [PREVIOUS_RUST_HOST_BINARY]\n"
            "       packaged_bootstrap.py active NIX_PACKAGE RUST_HOST_BINARY"
        )
    package, rust, *previous = (Path(argument).resolve() for argument in arguments)
    with TemporaryDirectory(prefix="sakti-packaged-bootstrap-") as directory:
        run(package, rust, Path(directory), previous[0] if previous else None)


if __name__ == "__main__":
    main(sys.argv[1:])
