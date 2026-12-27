"""Retry a Rust-format Integration over Iroh with disposable Git state."""

import json
import sqlite3
import sys
import time
import uuid
from pathlib import Path
from tempfile import TemporaryDirectory

from projects_parity import DB_FILE, RustHost, copy_store, envelope, git, iroh_host


def run(host, probe, library, root, *, with_sibling=False):
    with RustHost(host, root / "baseline"):
        pass
    database = copy_store(root / "baseline", root / "blood") / DB_FILE
    home = root / "home"
    home.mkdir()
    repo = root / "repo"
    repo.mkdir()
    mission, project, build, attempt, operation, approval, retry = (
        str(uuid.uuid4()) for _ in range(7)
    )
    abandoned_attempt, notice = (str(uuid.uuid4()) for _ in range(2))
    slice_id = "legacy-slice"
    mission_branch = f"sakti/m/{mission}/{project}"
    worker_branch = f"sakti/w/{mission}/{attempt}"
    mission_tree = repo / "data" / "missions" / mission / "worktrees" / project
    worker_tree = repo / "data" / "missions" / mission / "workers" / attempt
    git(home, "init", "--initial-branch=main", cwd=repo)
    (repo / "README.md").write_text("baseline\n")
    git(home, "add", "README.md", cwd=repo)
    git(home, "commit", "-m", "baseline", cwd=repo)
    base = git(home, "rev-parse", "HEAD", cwd=repo)
    git(home, "worktree", "add", "-b", mission_branch, str(mission_tree), base, cwd=repo)
    git(home, "worktree", "add", "-b", worker_branch, str(worker_tree), base, cwd=repo)
    (worker_tree / "worker.txt").write_text("inherited worker result\n")
    git(home, "add", "worker.txt", cwd=worker_tree)
    git(home, "commit", "-m", "worker result", cwd=worker_tree)
    result = git(home, "rev-parse", "HEAD", cwd=worker_tree)

    sibling_id, sibling_attempt, sibling_operation = (str(uuid.uuid4()) for _ in range(3))
    sibling_slice = "foundation"
    deliverables = [{"id": slice_id, "title": "Finish inherited work", "project_id": project,
                     "requires": [sibling_slice] if with_sibling else [], "reference_ids": []}]
    project_specs = [{"project_id": project, "markdown": "Do the work."}]
    if with_sibling:
        sibling_repo = root / "foundation"
        sibling_repo.mkdir()
        git(home, "init", "--initial-branch=main", cwd=sibling_repo)
        (sibling_repo / "README.md").write_text("foundation\n")
        git(home, "add", "README.md", cwd=sibling_repo)
        git(home, "commit", "-m", "foundation baseline", cwd=sibling_repo)
        sibling_base = git(home, "rev-parse", "HEAD", cwd=sibling_repo)
        sibling_branch = f"sakti/m/{mission}/{sibling_id}"
        sibling_worker = f"sakti/w/{mission}/{sibling_attempt}"
        sibling_tree = sibling_repo / "data" / "missions" / mission / "worktrees" / sibling_id
        sibling_worker_tree = sibling_repo / "data" / "missions" / mission / "workers" / sibling_attempt
        git(home, "worktree", "add", "-b", sibling_branch, str(sibling_tree), sibling_base, cwd=sibling_repo)
        git(home, "worktree", "add", "-b", sibling_worker, str(sibling_worker_tree), sibling_base, cwd=sibling_repo)
        (sibling_worker_tree / "foundation.txt").write_text("prior integrated result\n")
        git(home, "add", "foundation.txt", cwd=sibling_worker_tree)
        git(home, "commit", "-m", "foundation result", cwd=sibling_worker_tree)
        sibling_tip = git(home, "rev-parse", "HEAD", cwd=sibling_worker_tree)
        git(home, "merge", "--ff-only", sibling_tip, cwd=sibling_tree)
        deliverables.insert(0, {"id": sibling_slice, "title": "Integrated foundation", "project_id": sibling_id,
                                "requires": [], "reference_ids": []})
        project_specs.append({"project_id": sibling_id, "markdown": "Preserve the foundation."})

    specification = json.dumps({
        "mission_id": mission, "revision": 1, "origin": "user",
        "content": {
            "markdown": "# Inherited Build\n",
            "projects": project_specs,
            "deliverables": deliverables,
        },
    })
    common_dir = repo / ".git"
    location = json.dumps({"root": str(repo), "common": str(common_dir),
                           "root_id": "1:1", "common_id": "1:2"})
    # Construct a failed integration in the actual schema opened by RustHost.
    with sqlite3.connect(database) as db:
        db.execute("INSERT INTO projects(project_id,name,root_path,common_dir) VALUES(?,'legacy',?,?)",
                   (project, str(repo), str(common_dir)))
        db.execute("INSERT INTO mission_approvals(sequence,mission_id,proposal_id,revision,conversation_id,brief_json,selection_json) "
                   "VALUES(1,?,?,1,?,'{}','{}')", (mission, approval, approval))
        db.execute("INSERT INTO mission_delivery_gate(mission_id,spec_revision,approved_revision,build_id) VALUES(?,1,1,?)",
                   (mission, build))
        db.execute("INSERT INTO build_authorizations(build_id,mission_id,revision,specification,state) VALUES(?,?,1,?,'ready')",
                   (build, mission, specification))
        db.execute("INSERT INTO build_members(build_id,project_id,base_branch,base_commit,branch,location,directory_id,path,state) "
                   "VALUES(?,?,'refs/heads/main',?,?,?,'dir',?,'ready')",
                   (build, project, base, mission_branch, location, str(mission_tree)))
        db.execute("INSERT INTO build_operations(request_id,build_id,kind,payload) VALUES(?,?,'approve','{}')",
                   (approval, build))
        graph = {"slices": [
            {"id": item["id"], "project_id": item["project_id"], "title": item["title"],
             "objective": "Finish inherited work", "depends_on": item["requires"]}
            for item in deliverables
        ]}
        db.execute("INSERT INTO slice_generations(build_id,operation_id,state,graph) VALUES(?,?,'ready',?)",
                   (build, str(uuid.uuid4()), json.dumps(graph)))
        db.execute("INSERT INTO lifecycle_state(build_id,phase,round,version,resume_required) VALUES(?,'build',1,1,0)", (build,))
        db.execute("INSERT INTO lifecycle_worker_attempts(attempt_id,build_id,slice_id,project_id,base_commit,branch,path,directory_id,state,version,permission_mode) "
                   "VALUES(?,?,?,?,?,?,?,'dir','completed',1,'full_access')",
                   (attempt, build, slice_id, project, base, worker_branch, str(worker_tree)))
        db.execute("INSERT INTO lifecycle_current_workers(build_id,slice_id,project_id,attempt_id) VALUES(?,?,?,?)",
                   (build, slice_id, project, attempt))
        db.execute("INSERT INTO lifecycle_worker_attempts(attempt_id,build_id,slice_id,project_id,"
                   "base_commit,branch,path,directory_id,state,version,permission_mode,error_code) "
                   "VALUES(?,?,?,?,?,?,?,'old-dir','failed',2,'full_access','dirty_worktree')",
                   (abandoned_attempt, build, slice_id, project, base,
                    f"sakti/w/{mission}/{abandoned_attempt}", str(worker_tree.with_name(abandoned_attempt))))
        db.execute("INSERT INTO worker_recovery_notices(notice_id,attempt_id,worker_version,phase_version,error_code,state) "
                   "VALUES(?,?,2,1,'dirty_worktree','dispatching')", (notice, abandoned_attempt))
        db.execute("INSERT INTO lifecycle_completed_attempts(attempt_id,result_commit) VALUES(?,?)", (attempt, result))
        db.execute("INSERT INTO wi_operations(operation_id,build_id,slice_id,project_id,attempt_id,evidence,state,before_oid,error_code) "
                   "VALUES(?,?,?,?,?,'{}','conflict',?,'integration_conflict')",
                   (operation, build, slice_id, project, attempt, base))
        if with_sibling:
            common = sibling_repo / ".git"
            pinned = json.dumps({"root": str(sibling_repo), "common": str(common),
                                 "root_id": "1:1", "common_id": "1:2"})
            db.execute("INSERT INTO projects(project_id,name,root_path,common_dir) VALUES(?,'foundation',?,?)",
                       (sibling_id, str(sibling_repo), str(common)))
            db.execute("INSERT INTO build_members(build_id,project_id,base_branch,base_commit,branch,location,directory_id,path,state) "
                       "VALUES(?,?,'refs/heads/main',?,?,?,'dir',?,'ready')",
                       (build, sibling_id, sibling_base, sibling_branch, pinned, str(sibling_tree)))
            db.execute("INSERT INTO lifecycle_worker_attempts(attempt_id,build_id,slice_id,project_id,base_commit,branch,path,directory_id,state,version,permission_mode) "
                       "VALUES(?,?,?,?,?,?,?,'dir','completed',1,'full_access')",
                       (sibling_attempt, build, sibling_slice, sibling_id, sibling_base, sibling_worker, str(sibling_worker_tree)))
            db.execute("INSERT INTO lifecycle_current_workers(build_id,slice_id,project_id,attempt_id) VALUES(?,?,?,?)",
                       (build, sibling_slice, sibling_id, sibling_attempt))
            db.execute("INSERT INTO lifecycle_completed_attempts(attempt_id,result_commit) VALUES(?,?)",
                       (sibling_attempt, sibling_tip))
            db.execute("INSERT INTO lifecycle_integrations(build_id,slice_id,project_id,attempt_id,previous_mission_commit,mission_commit) "
                       "VALUES(?,?,?,?,?,?)", (build, sibling_slice, sibling_id, sibling_attempt, sibling_base, sibling_tip))
            db.execute("INSERT INTO wi_operations(operation_id,build_id,slice_id,project_id,attempt_id,evidence,state,before_oid,candidate) "
                       "VALUES(?,?,?,?,?,'{}','integrated',?,?)",
                       (sibling_operation, build, sibling_slice, sibling_id, sibling_attempt, sibling_base, sibling_tip))

    env = {"SAKTI_BLOOD_PLAN_DB": str(database), "SAKTI_BLOOD_BUILD": "1",
           "SAKTI_BLOOD_MULTI_PROJECT": "1", "SAKTI_BLOOD_DATA_DIR": str(database.parent)}
    prefix = f"/v1/missions/{mission}"
    inventory = json.dumps(envelope("GET", f"{prefix}/worker-integrations")).encode()
    request = json.dumps(envelope("POST", f"{prefix}/worker-integrations/{attempt}/retry", {"request_id": retry})).encode()
    recovery_path = f"{prefix}/work-slices/{slice_id}/attempts/{abandoned_attempt}/recovery"
    recovery_request = json.dumps(envelope("GET", recovery_path)).encode()
    branch = f"refs/heads/sakti/blood-missions/{build}"
    with iroh_host(probe, library, database, plan_env=env) as (call, _):
        before = call(inventory)
        assert before["status"] == 200, before
        with sqlite3.connect(database) as db:
            assert db.execute("SELECT state FROM worker_recovery_notices WHERE notice_id=?", (notice,)).fetchone() == (
                "unavailable",
            )
        recovery = call(recovery_request)
        assert recovery == {"status": 200, "body": {
            "attempt_id": abandoned_attempt, "state": "unavailable", "advice": None,
        }}, recovery
        unknown_recovery = call(json.dumps(envelope("GET", recovery_path.replace(
            abandoned_attempt, str(uuid.uuid4())
        ))).encode())
        assert unknown_recovery == {"status": 404, "body": {"code": "attempt_not_found"}}, unknown_recovery
        entries = {entry["attempt"]["attempt_id"]: entry for entry in before["body"]["integrations"]}
        entry = entries[attempt]
        assert entry["attempt"]["attempt_id"] == attempt and entry["state"] == "conflict", entry
        if with_sibling:
            original_receipt = entries[sibling_attempt]["receipt"]
            assert original_receipt["mission_commit"] == sibling_tip
        assert call(request) == {"status": 202, "body": {"request_id": retry}}
        deadline = time.monotonic() + 20
        while True:
            with sqlite3.connect(database) as db:
                persisted = db.execute(
                    "SELECT s.state,s.attempt_id,i.commit_oid FROM blood_multi_slices s "
                    "LEFT JOIN blood_multi_integrations i USING(build_id,slice_id) "
                    "WHERE s.build_id=? AND s.slice_id=?", (build, slice_id),
                ).fetchone()
            if persisted and persisted[0] == "integrated":
                break
            assert time.monotonic() < deadline, persisted
            time.sleep(0.08)
        assert persisted[1] == attempt
        integrated = persisted[2]
        assert git(home, "rev-parse", branch, cwd=repo) == integrated
        assert git(home, "show", f"{integrated}:worker.txt", cwd=repo) == "inherited worker result"
    with iroh_host(probe, library, database, plan_env=env) as (call, _):
        assert call(recovery_request) == recovery
        assert call(request) == {"status": 200, "body": {"request_id": retry}}
        after = call(inventory)
        assert after["status"] == 200, after
        entries = {entry["attempt"]["attempt_id"]: entry for entry in after["body"]["integrations"]}
        entry = entries[attempt]
        assert entry["attempt"]["attempt_id"] == attempt and entry["state"] == "integrated", entry
        assert entry["receipt"]["mission_commit"] == integrated, entry
        if with_sibling:
            assert entries[sibling_attempt]["receipt"] == original_receipt
            assert git(home, "rev-parse", sibling_branch, cwd=sibling_repo) == sibling_tip
            assert git(home, "rev-parse", branch, cwd=sibling_repo) == sibling_tip
    assert git(home, "rev-parse", branch, cwd=repo) == integrated
    assert git(home, "rev-parse", worker_branch, cwd=repo) == result
    with sqlite3.connect(database) as db:
        assert db.execute("SELECT attempt_id FROM blood_integration_retries WHERE mission_id=?", (mission,)).fetchall() == [(attempt,)]
    print("Legacy Integration retry Iroh passed: original attempt, one Git publication, and replay after restart")


if __name__ == "__main__":
    if len(sys.argv) != 4:
        raise SystemExit("usage: legacy_integration_retry.py HOST_BINARY PROBE_BINARY LIBHOST_BLOOD_SO")
    with TemporaryDirectory(prefix="sakti-legacy-integration-io-") as directory:
        run(*(Path(value).resolve() for value in sys.argv[1:]), Path(directory))
    with TemporaryDirectory(prefix="sakti-legacy-integration-multi-") as directory:
        run(*(Path(value).resolve() for value in sys.argv[1:]), Path(directory), with_sibling=True)
