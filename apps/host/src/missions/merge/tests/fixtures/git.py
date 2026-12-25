"""Local disposable Git/SQLite fixture only. No remotes, user settings or hooks."""
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import uuid

HOST = next(parent for parent in Path(__file__).resolve().parents
            if (parent / "tests/fixtures/mission-service-schema-paths.json").is_file())
SRC = HOST / "src"


def git(repo, *args):
    return subprocess.check_output(
        ["git", "-c", "core.hooksPath=/dev/null", "-c", "user.name=Test",
         "-c", "user.email=test@localhost", *args], cwd=repo, text=True,
        env={"PATH": os.environ["PATH"], "GIT_CONFIG_NOSYSTEM": "1",
             "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_ALLOW_PROTOCOL": ""},
        timeout=10).strip()


def candidate_commit(repo, target, mission):
    """The exact deterministic combined candidate the Host records."""
    tree = subprocess.check_output(
        ["git", "merge-tree", "--write-tree", "--name-only",
         "--no-messages", "-z", target, mission], cwd=repo,
        env={"PATH": os.environ["PATH"], "GIT_CONFIG_NOSYSTEM": "1",
             "GIT_CONFIG_GLOBAL": "/dev/null"}).split(b"\0")[0].decode()
    raw = (f"tree {tree}\nparent {target}\nparent {mission}\n"
           "author Sakti <mission@localhost> 1000000000 +0000\n"
           "committer Sakti <mission@localhost> 1000000000 +0000\n\n"
           "Merge approved Mission result\n")
    return subprocess.check_output(
        ["git", "hash-object", "-t", "commit", "-w", "--stdin"], cwd=repo,
        input=raw, text=True,
        env={"PATH": os.environ["PATH"], "GIT_CONFIG_NOSYSTEM": "1",
             "GIT_CONFIG_GLOBAL": "/dev/null"}).strip()


def stamp(p):
    return f"{p.stat().st_dev}:{p.stat().st_ino}"


def commit(repo, data):
    (repo / "data.json").write_text(data + "\n")
    git(repo, "add", "data.json")
    git(repo, "commit", "-qm", "fixture")
    return git(repo, "rev-parse", "HEAD")


def seed(tmp, variant, existing=False):
    assert existing or not any(tmp.iterdir())
    cases = json.loads((SRC / "missions/contract/fixtures/cases.json").read_text())
    review = cases["passed_review"]
    mid, bid = review["build"]["mission_id"], review["build"]["build_id"]
    db = sqlite3.connect(tmp / "host.sqlite3")
    if not existing:
        db.execute("PRAGMA journal_mode=WAL")
    db.execute("PRAGMA foreign_keys=ON")
    paths = json.loads((HOST / "tests/fixtures/mission-service-schema-paths.json").read_text())
    for schema in ([] if existing else paths["merge"]):
        db.executescript((HOST / schema).read_text())
    db.executescript("""
      INSERT INTO mission_proposals VALUES(1,'prop','origin',1);
      INSERT INTO mission_revisions VALUES('prop',1,'{}','{}');
    """)
    leader = {"configuration": {"agent_id": "fixture", "model": None, "options": {}},
              "profile_id": None}
    db.execute("INSERT INTO mission_approvals VALUES(1,?,'prop',1,'chat','{}',?)",
               (mid, json.dumps(leader)))
    db.execute("INSERT INTO mission_delivery_gate VALUES(?,1,1,?)", (mid, bid))
    db.execute("INSERT INTO build_authorizations(build_id,mission_id,revision,specification,state,error) VALUES(?,?,1,'{}','ready',NULL)", (bid, mid))
    for n, project in enumerate(review["projects"]):
        pid = project["project_id"]
        repo = tmp / str(n)
        repo.mkdir()
        git(repo, "init", "-qb", "main")
        base = commit(repo, '{"a":0}')
        tree = tmp / "missions" / mid / "worktrees" / pid
        tree.parent.mkdir(parents=True, exist_ok=True)
        branch = f"sakti/m/{mid}/{pid}"
        git(repo, "worktree", "add", "-qb", branch, str(tree), base)
        project["mission_commit"] = commit(tree, '{"a": 1}')
        project["target_branch"] = "refs/heads/main"
        project["target_commit"] = base
        if n == 1 and variant in ("same", "different"):
            value = 1 if variant == "same" else 2
            project["target_commit"] = commit(repo, '{"a":%s}' % value)
        if n == 1 and variant == "diverged":
            (repo / "independent").write_text("target\n")
            git(repo, "add", "independent")
            git(repo, "commit", "-qm", "target")
            project["target_commit"] = git(repo, "rev-parse", "HEAD")
            # A diverged review pins the exact combined candidate; an old
            # review without one can no longer be merged.
            project["merge_candidate"] = candidate_commit(
                repo, project["target_commit"], project["mission_commit"])
        if n == 0 and variant == "detached":
            git(repo, "switch", "--detach", "-q")
        loc = {"root": str(repo), "common": str(repo / ".git"),
               "root_id": stamp(repo), "common_id": stamp(repo / ".git")}
        db.execute("INSERT INTO mission_members VALUES(?,?,?,'{}')", (mid, n, pid))
        db.execute("""INSERT INTO build_members VALUES
                   (?,?,'refs/heads/main',?,?,?,?,?,'ready',NULL)""",
                   (bid, pid, base, branch, json.dumps(loc), stamp(tree), str(tree)))
    cases["merged_api_result"] = review["projects"][0]["mission_commit"]
    db.execute("INSERT INTO lifecycle_state VALUES(?,'in_review',1,1,?,0,NULL)",
               (bid, review["review_id"]))
    db.execute("INSERT INTO lifecycle_reviews VALUES(?,?,1,?,?)",
               (review["review_id"], bid, json.dumps(review), json.dumps(cases["pass"])))
    if variant == "moved":
        cases["moved_unmerged_target"] = commit(tmp / "1", '{"a":3}')
    db.commit()
    assert not db.execute("PRAGMA foreign_key_check").fetchall()
    db.close()
    return cases


def smoke():
    # Probe the real two-tree update under a prepared ref CAS; not a Rust test substitute.
    with tempfile.TemporaryDirectory() as temp:
        tmp = Path(temp).resolve()
        cases = seed(tmp, "same")
        a, b = cases["passed_review"]["projects"]
        repo = tmp / "0"
        before, after = a["target_commit"], cases["merged_api_result"]
        witness = "refs/sakti/mission-merge/" + str(uuid.uuid4())
        child = subprocess.Popen(["git", "-c", "core.hooksPath=/dev/null", "update-ref",
                                  "--no-deref", "--stdin"], cwd=repo, text=True,
                                 stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                 env={"PATH": os.environ["PATH"], "GIT_CONFIG_NOSYSTEM": "1",
                                      "GIT_CONFIG_GLOBAL": "/dev/null"})
        try:
            child.stdin.write(f"start\nupdate refs/heads/main {after} {before}\n"
                              f"create {witness} {after}\nprepare\n")
            child.stdin.flush()
            assert child.stdout.readline() == "start: ok\n"
            assert child.stdout.readline() == "prepare: ok\n"
            git(repo, "read-tree", "-m", "-u", before, after)
            assert git(repo, "rev-parse", "HEAD") == before
            git(repo, "diff-index", "--cached", "--quiet", after, "--")
            git(repo, "diff-files", "--quiet", "--")
            assert child.communicate("commit\n", timeout=5)[0] == "commit: ok\n"
            assert child.returncode == 0
        finally:
            if child.poll() is None:
                child.kill()
                child.wait()
        assert git(repo, "rev-parse", "HEAD") == git(repo, "rev-parse", witness) == after
        assert not git(repo, "status", "--porcelain")
        try:
            git(tmp / "1", "merge-tree", "--write-tree", "-z", "--name-only",
                "--no-messages", b["target_commit"], b["mission_commit"])
        except subprocess.CalledProcessError as e:
            assert e.returncode == 1 and "data.json" in e.output.split("\0")
        else:
            raise AssertionError("expected conflict")
        print("PASS: fixture DB, checked-out prepared CAS, witness, clean index and real conflict")


if __name__ == "__main__":
    if len(sys.argv) == 1:
        smoke()
    else:
        print(json.dumps(seed(Path(sys.argv[1]).resolve(), sys.argv[2])))
