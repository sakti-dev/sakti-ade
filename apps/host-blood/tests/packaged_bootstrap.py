"""Exercise fresh and adopted databases through the packaged Blood Host."""

import json
import os
import shutil
import sqlite3
import subprocess
import sys
import time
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


def resolve_probe(package):
    env_probe = os.environ.get("SAKTI_IROH_PROBE")
    if env_probe:
        probe = Path(env_probe).resolve()
        assert probe.is_file(), f"missing SAKTI_IROH_PROBE: {probe}"
        return probe
    for candidate in (
        package / "bin" / "sakti-iroh-probe",
        Path(__file__).resolve().parents[3] / "target" / "debug" / "sakti-iroh-probe",
    ):
        if candidate.is_file():
            return candidate
    raise SystemExit(
        "missing sakti-iroh-probe; build it with "
        "`forge build --locked -p sakti-iroh-ffi --bin sakti-iroh-probe --jobs 2` "
        "or set SAKTI_IROH_PROBE"
    )


def delivery(package, database, home, *, adopted_project=None, toolkits=False):
    database.parent.mkdir(parents=True, exist_ok=True)
    home.mkdir()
    check_plan_to_delivery(
        resolve_probe(package),
        None,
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
        assert contender.returncode != 0 and (
            "already in use" in contender.stderr or "exclusively lock" in contender.stderr
        ), contender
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
    reviewer = control / "blood-reviewer"
    reviewer.write_text(f"#!{sys.executable}\n" + r'''
import json
import sys

def send(frame):
    print(json.dumps({"jsonrpc": "2.0", **frame}), flush=True)

for line in sys.stdin:
    message = json.loads(line)
    method = message["method"]
    if method == "session/prompt":
        assert "Verify reviewer" in json.dumps(message["params"]), message
        transport = (message["params"].get("_meta") or {}).get("saktiTools")
        if transport:
            send({"method": transport["call"], "id": 21, "params": {
                "sessionId": "handoff-review", "binding": transport["binding"],
                "name": "sakti_codemode", "arguments": {"code":
                    "await tool_call({name:'verify.commit',arguments:{}});"
                    "return await tool_call({name:'verify.submit_verdict',"
                    "arguments:{verdict:'passed',summary:'Handoff verified.'}});"
                },
            }})
            reply = json.loads(sys.stdin.readline())
            assert reply["id"] == 21 and not reply["result"]["isError"], reply
        send({"method": "session/update", "params": {"sessionId": "handoff-review", "update": {
            "sessionUpdate": "agent_message_chunk",
            "content": {"type": "text", "text": '{"verdict":"passed","summary":"Handoff verified."}'},
        }}})
    result = {
        "initialize": {"protocolVersion": 1},
        "_auth/status": {"authenticated": True, "configError": None},
        "session/new": {"sessionId": "handoff-review"},
        "session/prompt": {"stopReason": "end_turn"},
    }[method]
    send({"id": message["id"], "result": result})
''')
    reviewer.chmod(0o700)
    python = Path(sys.executable).resolve()
    closure = subprocess.check_output(["nix-store", "-qR", Path(*python.parts[:4])], text=True)
    plan_env = {
        "SAKTI_BLOOD_VIBE_BIN": str(reviewer),
        "SAKTI_BLOOD_VIBE_CWD": str(adopted["workspace"]),
        "SAKTI_BLOOD_MERGE": "1",
        "SAKTI_BLOOD_RESTRICTED_PROVIDER": json.dumps({
            "launcher": shutil.which("bwrap"), "executable": str(python),
            "runtime_roots": closure.splitlines(),
            "arguments": ["-I", "-c", Path(__file__).with_name("restricted_worker_acp.py").read_text(),
                          adopted["project_root"]],
        }),
    }

    probe = resolve_probe(package)

    def host(*, crash=False):
        return iroh_host(probe, None,
                         database, plan_env=plan_env, packaged=package / "bin" / "sakti-host-blood",
                         crash=crash)

    def request(method, path, body=None):
        return call(json.dumps(envelope(method, path, body)).encode())

    def wait(route, ready):
        deadline = time.monotonic() + 25
        while True:
            reply = request("GET", f"{prefix}/{route}")
            assert reply["status"] == 200, reply
            if ready(reply["body"]):
                return reply["body"]
            assert time.monotonic() < deadline, (route, reply, request("GET", f"{prefix}/work-slices"))
            time.sleep(0.08)

    def resume(body, status):
        assert request("POST", f"{prefix}/resume-all", body) == {
            "status": status, "body": body,
        }

    def pending():
        result = wait("workers/permissions", lambda data: any(
            row["status"] == "pending" for row in data["entries"]
        ))
        return next(row for row in result["entries"] if row["status"] == "pending")

    def decide(row, status):
        path = f"{prefix}/workers/{row['attempt_id']}/permissions/{row['permission_id']}"
        response = request("POST", path, {"request_id": str(uuid.uuid4()), "decision": "allow"})
        assert response["status"] == status, response

    conversion = {"request_id": str(uuid.uuid4())}
    home = control / "home"
    checkout = Path(adopted["project_root"])
    worktree = Path(adopted["worktree"])
    for path, expected in ((checkout, adopted["oids"]["project_head"]),
                           (worktree, adopted["oids"]["worktree_head"])):
        assert git(home, "rev-parse", "HEAD", cwd=path) == expected

    with host(crash=True) as (call, _):

        projects = request("GET", "/v1/projects")
        assert projects["status"] == 200, projects
        rows = projects["body"]["projects"]
        assert len(rows) == 1 and rows[0]["project_id"] == project, rows
        assert rows[0]["root_path"] == adopted["project_root"], rows
        lifecycle = request("GET", f"{prefix}/lifecycle")
        assert lifecycle["status"] == 200, lifecycle
        assert lifecycle["body"]["build_id"] == build, lifecycle
        assert lifecycle["body"]["phase"] == "build", lifecycle
        assert lifecycle["body"]["blocker"] == "host_interrupted", lifecycle
        assert lifecycle["body"]["resume_required"], lifecycle
        duplicate = request("POST", f"{prefix}/build", {
            "request_id": str(uuid.uuid4()), "revision": 1,
        })
        assert duplicate == {"status": 409, "body": {"code": "build_exists"}}, duplicate
        permission = {"request_id": str(uuid.uuid4()), "permission_mode": "ask_for_approval"}
        changed = request("PUT", f"{prefix}/workers/permission-mode", permission)
        assert changed["status"] == 202, changed
        resume(conversion, 202)
        resume(conversion, 200)
        old = pending()
        assert old["path"] == "RESULT.md", old
        assert not (checkout / "RESULT.md").exists()

    with host() as (call, _):
        resume(conversion, 200)
        decide(old, 409)
        recovery = {"request_id": str(uuid.uuid4())}
        resume(recovery, 202)
        resume(recovery, 200)
        fresh = pending()
        assert fresh["attempt_id"] == old["attempt_id"] and fresh["generation"] == old["generation"] + 1
        assert fresh["permission_id"] != old["permission_id"]
        decide(fresh, 202)
        verified = wait("verify", lambda value: value and value["phase"] == "in_review")
        merge = {"request_id": str(uuid.uuid4()), "review_id": verified["review"]["review_id"]}
        accepted = request("POST", f"{prefix}/merge", merge)
        assert accepted["status"] == 202, accepted
        wait("merge", lambda value: value and value["phase"] == "done")
        landed = git(home, "rev-parse", "HEAD", cwd=checkout)
        assert (checkout / "RESULT.md").read_text() == "guarded\n"
        assert git(home, "log", "--format=%H", f"{adopted['oids']['project_head']}..HEAD",
                   "--", "RESULT.md", cwd=checkout).splitlines() == [landed]

    with host() as (call, _):
        resume(conversion, 200)
        resume(recovery, 200)
        assert request("POST", f"{prefix}/merge", merge)["status"] == 200
        assert request("GET", f"{prefix}/lifecycle")["body"]["phase"] == "done"
        assert git(home, "rev-parse", "HEAD", cwd=checkout) == landed
    assert authorizations() == original_builds
    restored = restore_snapshot(snapshot, root / "restored", rust)
    assert restored["mission_id"] == mission and restored["build_id"] == build, restored
    snapshot_unchanged(snapshot)
    print("Active Build cutover passed: stable IDs, crash recovery, one Git effect, replay, and Rust restore")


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
