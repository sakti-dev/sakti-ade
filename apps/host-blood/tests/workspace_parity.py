"""Exercise Workspace files, Git views, and managed scripts over Iroh."""

import json
import os
import sys
import time
from pathlib import Path
from tempfile import TemporaryDirectory

from plan_to_delivery import check_plan_to_delivery
from projects_parity import DB_FILE, RustHost, copy_store, envelope, git, iroh_host, make_checkout, project_store


def request(call, method, path, expected, body=None):
    reply = call(json.dumps(envelope(method, path, body)).encode())
    assert reply["status"] == expected, (method, path, reply)
    return reply["body"]


def until(read, predicate):
    deadline = time.monotonic() + 10
    while True:
        value = read()
        if predicate(value):
            return value
        assert time.monotonic() < deadline, value
        time.sleep(0.05)


def pid_exists(pid):
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    return True


def check_scripts(probe, library, database, home):
    checkout = make_checkout(home, database.parent / "scripts-project", "original")
    (checkout / "package.json").write_text(json.dumps({
        "packageManager": "npm@10",
        "scripts": {"dev": "fixture dev", "logs": "fixture logs"},
        "sakti": {"scriptGroups": {"Development": ["dev", "logs"]}},
    }))
    special = checkout / "with space.txt"
    special.write_text("encoded path\n")
    git(home, "add", ".", cwd=checkout)
    git(home, "commit", "-qm", "add script manifest", cwd=checkout)
    (checkout / "README.md").write_text("staged\n")
    git(home, "add", "README.md", cwd=checkout)
    (checkout / "README.md").write_text("unstaged\n")
    (checkout / "untracked.txt").write_text("untracked\n")
    (checkout / "link").symlink_to("/dev/null")

    binary_dir = database.parent / "bin"
    binary_dir.mkdir()
    manager = binary_dir / "npm"
    manager.write_text(f"#!{sys.executable}\n" + r'''
import os
import sys
import time

assert sys.argv[1:] == ["run", "dev"]
print(f"fixture pid={os.getpid()}", flush=True)
print("stderr retained", file=sys.stderr, flush=True)
while True:
    time.sleep(1)
''')
    manager.chmod(0o700)
    env = {
        "PATH": f"{binary_dir}{os.pathsep}{os.environ['PATH']}",
        "SAKTI_BLOOD_PLAN_DB": str(database),
        "SAKTI_BLOOD_DATA_DIR": str(database.parent),
    }
    with iroh_host(probe, library, database, plan_env=env) as (call, _):
        project = request(call, "POST", "/v1/projects", 201, {"path": str(checkout)})
        prefix = f"/v1/projects/{project['project_id']}"
        listing = request(call, "GET", f"{prefix}/files", 200)
        assert {"README.md", "with space.txt", "untracked.txt"} <= set(listing["paths"]), listing
        assert "link" not in listing["paths"]
        assert request(call, "GET", f"{prefix}/files?path=with%20space.txt", 200)["source"] == "encoded path\n"
        request(call, "GET", f"{prefix}/files?path=..%2Fhost.sqlite3", 400)
        changes = request(call, "GET", f"{prefix}/git", 200)
        for key, name in (("staged", "README.md"), ("unstaged", "README.md"), ("untracked", "untracked.txt")):
            assert name in [entry["path"] for entry in changes[key]["entries"]], changes
        route = f"{prefix}/scripts"
        view = request(call, "GET", route, 200)
        scripts = {script["name"]: script["id"] for script in view["projects"][0]["scripts"]}
        assert view["projects"][0]["splits"][0]["script_ids"] == [scripts["dev"], scripts["logs"]]
        def action(kind):
            return request(call, "POST", route, 200, {"action": kind, "script_id": scripts["dev"]})["run"]

        first = action("run")
        assert action("run")["run_id"] == first["run_id"]
        def observed():
            runs = request(call, "GET", route, 200)["runs"]
            return next(run for run in runs if run["script_id"] == scripts["dev"])

        def output_ready(run):
            return "fixture pid=" in run["output"] and "stderr retained" in run["output"]

        running = until(observed, output_ready)
        pid = int(running["output"].split("fixture pid=")[1].splitlines()[0])
        second = action("restart")
        assert second["run_id"] != first["run_id"]
        assert not pid_exists(pid)
        running = until(observed, output_ready)
        second_pid = int(running["output"].split("fixture pid=")[1].splitlines()[0])
        stopped = action("stop")
        assert stopped["state"] == "stopped" and "stderr retained" in stopped["output"], stopped
        assert not pid_exists(second_pid)
    with iroh_host(probe, library, database, plan_env=env) as (call, _):
        assert request(call, "GET", route, 200)["runs"] == [stopped]
        live = action("run")
        running = until(observed, output_ready)
        assert running["run_id"] == live["run_id"]
        shutdown_pid = int(running["output"].split("fixture pid=")[1].splitlines()[0])
    assert not pid_exists(shutdown_pid)
    with iroh_host(probe, library, database, plan_env=env) as (call, _):
        recovered = observed()
        assert recovered["run_id"] == live["run_id"] and recovered["state"] == "interrupted", recovered
        assert recovered["output"] == running["output"]


def check_mission(call, prefix, ids, repositories):
    api = repositories[0]
    (api / "RESULT.md").write_text("local checkout edit\n")
    source = request(call, "GET", f"{prefix}/projects/{ids[0]}/files?path=RESULT.md", 200)
    assert source["source"] == "api-slice\n", source
    for project_id in ids:
        result = request(call, "GET", f"{prefix}/projects/{project_id}/diff", 200)
        assert "RESULT.md" in [entry["path"] for entry in result["integrated"]["entries"]], result
        assert result["unstaged"]["entries"] == [], result
    overview = request(call, "GET", f"{prefix}/git", 200)
    assert {project["project_id"] for project in overview["projects"]} == set(ids)
    assert all(not project["workers"] for project in overview["projects"]), overview
    route = f"{prefix}/scripts"
    catalog = request(call, "GET", route, 200)
    assert {item["id"] for item in catalog["projects"]} == set(ids), catalog
    assert all(item["scripts"][0]["name"] == "dev" for item in catalog["projects"]), catalog
    denied = request(call, "POST", route, 409, {"action": "run", "script_id": f"{ids[0]}:dev"})
    assert denied["code"] == "worktree_not_ready", denied


def run(host, probe, library, root):
    home = root / "home"
    home.mkdir()
    baseline = root / "baseline"
    with RustHost(host, baseline):
        pass
    project_only = project_store(baseline / DB_FILE, root / "project-only.sqlite3")
    with iroh_host(probe, library, project_only) as (call, _):
        assert request(call, "GET", "/v1/projects", 200) == {"projects": []}
    database = copy_store(baseline, root / "scripts") / DB_FILE
    check_scripts(probe, library, database, home)
    mission = copy_store(baseline, root / "mission") / DB_FILE
    check_plan_to_delivery(probe, library, mission, home, workspace_check=check_mission)
    print("Workspace Iroh passed: Project files and Git, managed restart and stop, durable logs, and Mission committed views")


if __name__ == "__main__":
    if len(sys.argv) != 4:
        raise SystemExit("usage: workspace_parity.py HOST_BINARY PROBE_BINARY LIBHOST_BLOOD_SO")
    binaries = (Path(arg).resolve() for arg in sys.argv[1:])
    with TemporaryDirectory(prefix="sakti-workspace-") as directory:
        run(*binaries, Path(directory))
