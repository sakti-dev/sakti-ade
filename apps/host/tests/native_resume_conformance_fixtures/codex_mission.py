"""Read-only acceptance for a finished disposable live Mission, before and
after an operator restart. Never seeds, approves, dispatches or prints data.
"""
import http.client
import json
import os
from pathlib import Path
import re
import sqlite3
import subprocess
import sys
import uuid
from contextlib import closing


def check(value):
    if not value:
        raise ValueError


def get(port, mid, route):
    with closing(http.client.HTTPConnection("127.0.0.1", port, timeout=8)) as conn:
        conn.request("GET", f"/v1/missions/{mid}/{route}")
        response = conn.getresponse()
        check(response.status == 200)
        return json.loads(response.read(1024 * 1024))


def git(repo, *args):
    return subprocess.run(["git", "-C", str(repo), *args], check=True,
                          env={"PATH": os.environ["PATH"], "GIT_CONFIG_NOSYSTEM": "1",
                               "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_TERMINAL_PROMPT": "0"},
                          capture_output=True, text=True, timeout=8).stdout.strip()


def run():
    check(os.getenv("SAKTI_CODEX_MISSION_LIVE") == "1")
    root, repo, port, mid, worker, merged = sys.argv[1:]
    root, repo = Path(root), Path(repo)
    for path in (root, repo):
        check(path.is_absolute() and path.resolve(strict=True) == path and path.is_dir())
    check(root.stat().st_uid == os.getuid() and not root.stat().st_mode & 0o077)
    check(str(uuid.UUID(mid)) == mid and port.isdecimal() and 0 < int(port) < 65536)
    for oid in (worker, merged):
        check(re.fullmatch(r"(?:[0-9a-f]{40}|[0-9a-f]{64})", oid))
    life, verify, merge = (get(int(port), mid, key) for key in ("lifecycle", "verify", "merge"))
    check(life["phase"] == "done" and life["resume_required"] is False
          and life["build"]["mission_id"] == mid and merge["state"] == "done"
          and verify["state"] == "passed" and verify["verdict"]["verdict"] == "passed")
    review = verify["review"]
    check(review["build"] == life["build"] and review["review_id"] == life["review_id"]
          == merge["review_id"] and merge["operation_id"])
    [project] = review["projects"]
    [result] = merge["projects"]
    check(project["project_id"] == result["project_id"] and result["state"] == "merged"
          and result["merged_commit"] == merged and project["mission_commit"] == worker
          and project["target_branch"] == "refs/heads/main")
    db = root / "host.sqlite3"
    check(db.is_file() and not db.is_symlink())
    with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)) as con:
        def rows(sql, *args):
            return con.execute(sql, args).fetchall()

        bid = life["build"]["build_id"]
        check(rows("SELECT project_id,review_id,reviewed_mission_commit,merged_commit "
                   "FROM lifecycle_merged_projects WHERE build_id=?", bid) ==
              [(result["project_id"], review["review_id"], worker, merged)])
        check(rows("SELECT count(*) FROM worker_runs") == [(1,)])
        [(op, native_id, attempt)] = rows("""
            SELECT r.operation_id, d.native_id, r.attempt_id
            FROM worker_runs r JOIN worker_native_dispatches d
            USING(operation_id,attempt_id,generation) JOIN lifecycle_completed_attempts a
            USING(attempt_id) JOIN lifecycle_integrations i USING(attempt_id)
            WHERE d.adapter='codex' AND d.origin IS NULL AND r.reaped=1
            AND r.error_code IS NULL AND r.dispatch='dispatched' AND r.process_group>1
            AND i.build_id=? AND i.project_id=? AND a.result_commit=? AND i.mission_commit=?""",
            bid, project["project_id"], worker, worker)
        # Chat retains a clean boundary for another turn. A straight-through
        # Worker publishes directly after reap and never opens a chat boundary.
        if rows("SELECT 1 FROM worker_chat_attempts WHERE attempt_id=?", attempt):
            check(rows("SELECT clean_oid FROM worker_native_boundaries WHERE operation_id=?", op)
                  == [(worker,)])
        [(chosen,)] = rows("SELECT b.selection_json FROM verify_reviewer_bindings b "
                           "JOIN verify_runs v USING(run_id) WHERE v.review_id=?", review["review_id"])
        check(json.loads(chosen)["configuration"]["agent_id"] == "codex")
    check(all(str(uuid.UUID(value)) == value for value in (op, native_id, attempt)))
    rollouts = list((root / "worker-native" / attempt).glob(f"*/*/*/rollout-*-{native_id}.jsonl"))
    check(len(rollouts) == 1 and rollouts[0].is_file() and not rollouts[0].is_symlink())
    scopes = root / "acp-scopes"
    receipt = json.loads((scopes / f"worker-{op}.json").read_bytes())
    check(receipt["empty"] is True and receipt["operation"] == op and receipt["invocation"]
          and receipt["group"] and receipt["owner"] == json.loads((scopes / "owner").read_bytes())["key"]
          and receipt["launch"] == json.loads((scopes / f"worker-{op}.launch").read_bytes()))
    check(git(repo, "rev-parse", "refs/heads/main") == merged)
    git(repo, "merge-base", "--is-ancestor", worker, merged)
    check(git(repo, "rev-parse", worker + "^{tree}") == git(repo, "rev-parse", merged + "^{tree}"))


if __name__ == "__main__":
    try:
        run()
    except Exception:
        sys.exit("Codex Mission: incomplete or inconsistent evidence")
    print("Done, reviewed and merged commit, scoped native Worker: verified")
