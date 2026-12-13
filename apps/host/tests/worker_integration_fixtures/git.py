"""Real disposable repositories. Also a process barrier for the child Host test."""
import json
import os
import pathlib
import shutil
import sqlite3
import subprocess
import sys
import time
import uuid

Path = pathlib.Path
HERE = Path(__file__).resolve().parent
HOST = HERE.parent.parent
CASES = json.loads((HOST / "src/missions/contract/fixtures/cases.json").read_text())
BUILD = CASES["build"]
MID = BUILD["mission_id"]
BID = BUILD["build_id"]
PID = CASES["completed"]["key"]["project_id"]
AID = CASES["completed"]["key"]["attempt_id"]


def git(cwd, *args):
    env = dict(PATH=os.environ["PATH"], GIT_CONFIG_NOSYSTEM="1",
               GIT_CONFIG_GLOBAL="/dev/null", LC_ALL="C")
    return subprocess.check_output(
        ["git", "-c", "core.hooksPath=/dev/null", "-c", "user.name=Fixture",
         "-c", "user.email=fixture@localhost", *args], cwd=cwd, env=env,
        text=True).strip()


def stamp(p):
    return f"{p.stat().st_dev}:{p.stat().st_ino}"


def commit(path, filename, text):
    (path / filename).write_text(text)
    git(path, "add", filename)
    git(path, "commit", "-qm", filename)
    return git(path, "rev-parse", "HEAD")


def seed(root, mode):
    # Parent reserves a fresh unique directory. No system caches or user repo.
    assert root.is_absolute() and not any(root.iterdir())
    data = root / "data"
    mission = data / "missions" / MID
    (mission / "worktrees").mkdir(parents=True)
    (mission / "workers").mkdir()
    db = sqlite3.connect(data / "host.sqlite3")
    db.executescript("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;")
    for p in ["missions/schema.sql", "../../../contracts/delivery-gate.sql",
              "missions/specify/schema.sql", "missions/build/schema.sql",
              "missions/work_slices/schema.sql", "missions/diffs/schema.sql",
              "missions/lifecycle/schema.sql", "missions/integration/schema.sql"]:
        db.executescript((HOST / "src" / p).read_text())
    db.execute("INSERT INTO mission_proposals VALUES(1,'p','o',1)")
    db.execute("INSERT INTO mission_revisions VALUES('p',1,'{}','{}')")
    selection = {"configuration": {"agent_id": "fixture", "model": "frozen",
                                   "options": {}}, "profile_id": None}
    db.execute("INSERT INTO mission_approvals VALUES(1,?,'p',1,'chat','{}',?)",
               [MID, json.dumps(selection)])
    db.execute("INSERT INTO mission_delivery_gate VALUES(?,1,1,?)", [MID, BID])
    content = {"markdown": "frozen\n", "projects": []}
    spec = dict(mission_id=MID, revision=1, origin="user", source_turn_id=None,
                content=content)
    db.execute("INSERT INTO specify_revisions VALUES(?,1,'user',NULL,?)",
               [MID, json.dumps(content)])
    db.execute("INSERT INTO specify_approvals VALUES(?,1)", [MID])
    db.execute("INSERT INTO build_authorizations VALUES(?,?,1,?,'ready',NULL)",
               [BID, MID, json.dumps(spec)])
    projects = [PID]
    if mode == "parallel":
        projects.append(CASES["passed_review"]["projects"][1]["project_id"])
    slices = []
    for n, pid in enumerate(projects):
        repo = root / f"repo{n}"
        repo.mkdir()
        git(repo, "init", "-qb", "main")
        base = commit(repo, "tracked", "base\n")
        common = repo / ".git"
        location = dict(root=str(repo), common=str(common), root_id=stamp(repo),
                        common_id=stamp(common))
        tree = mission / "worktrees" / pid
        branch = f"sakti/m/{MID}/{pid}"
        git(repo, "worktree", "add", "-qb", branch, str(tree), base)
        projection = tree / ".agents" / "missions" / MID
        projection.mkdir(parents=True)
        (common / "info" / "exclude").write_text(f"/.agents/missions/{MID}/\n")
        (projection / "SPEC.md").write_text(content["markdown"])
        (projection / "PROJECT.md").write_text("No repository-specific appendix.\n")
        (projection / "manifest.json").write_text(json.dumps(dict(
            mission_id=MID, project_id=pid, build_id=BID, specification_revision=1,
            base_branch="refs/heads/main", base_commit=base)))
        db.execute("INSERT INTO mission_members VALUES(?,?,?,?)",
                   [MID, n, pid, json.dumps({"project_id": pid, "base_branch": "refs/heads/main"})])
        db.execute("""INSERT INTO build_members VALUES(?,?,'refs/heads/main',
                   ?,?,?,?,?,?,'ready',NULL)""",
                   [BID, pid, base, branch, json.dumps(location),
                    stamp(tree), stamp(projection), str(tree)])
        if mode == "conflict":
            commit(tree, "tracked", "mission\n")
        if mode == "diff":
            continue
        names = ["api", "sibling"] if mode == "parallel" and not n else ["api" if not n else "other"]
        for name in names:
            aid = AID if name == "api" else str(uuid.uuid4())
            worker = mission / "workers" / aid
            ref = f"sakti/w/{MID}/{aid}"
            git(repo, "worktree", "add", "-qb", ref, str(worker), base)
            result = base if mode == "noop" else commit(
                worker, "tracked" if mode == "conflict" else name, "worker\n")
            if mode == "already":
                git(tree, "merge", "--ff-only", result)
            db.execute("""INSERT INTO lifecycle_worker_attempts VALUES(
                ?,?,?,?,?,?,?,?,'completed',1,'full_access',NULL)""",
                       [aid, BID, name, pid, base, ref, str(worker), stamp(worker)])
            db.execute("INSERT INTO lifecycle_current_workers VALUES(?,?,?,?)",
                       [BID, name, pid, aid])
            db.execute("INSERT INTO lifecycle_completed_attempts VALUES(?,?)", [aid, result])
            slices.append(dict(id=name, project_id=pid, title=name, objective=name, depends_on=[]))
    if slices:
        slices.append(dict(id="dependent", project_id=projects[-1], title="dependent",
                           objective="wait", depends_on=["api"]))
        db.execute("INSERT INTO slice_generations VALUES(?,?,'ready',NULL,?)",
                   [BID, str(uuid.uuid4()), json.dumps(dict(slices=slices))])
    db.commit()
    assert not db.execute("PRAGMA foreign_key_check").fetchall()
    db.close()
    # PATH is changed only in the isolated test subprocess, never in the parent.
    binary = root / "bin"
    binary.mkdir()
    shim = binary / "git"
    shim.write_text(f"#!{sys.executable}\nimport runpy\nrunpy.run_path({str(Path(__file__).resolve())!r}, run_name='shim')['barrier']()\n")
    shim.chmod(0o700)
    (binary / "real").symlink_to(shutil.which("git"))


def barrier():
    root = Path(sys.argv[0]).resolve().parent.parent
    args = sys.argv[1:]
    real = str(root / "bin" / "real")
    if "update-ref" in args and str(PID) in " ".join(args) and not (root / "release").exists():
        (root / "at-cas").touch()
        for _ in range(1500):
            if (root / "release").exists():
                break
            time.sleep(.01)
        else:
            sys.exit(3)
    os.execv(real, ["git", *args])


if __name__ == "__main__":
    if Path(__file__).name == "git":
        barrier()
    else:
        seed(Path(sys.argv[1]), sys.argv[2])
