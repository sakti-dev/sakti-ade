"""Fixture-only seed, after Host migrations and BEFORE any Worker execution."""
import json
import os
import sqlite3
import subprocess
import uuid
from contextlib import closing


def new_id():
    return str(uuid.uuid4())


def stamp(path):
    info = path.stat()
    return f"{info.st_dev}:{info.st_ino}"


def git(directory, *args):
    env = dict(PATH=os.environ["PATH"], GIT_CONFIG_GLOBAL="/dev/null",
               GIT_CONFIG_NOSYSTEM="1", GIT_ALLOW_PROTOCOL="", GIT_TERMINAL_PROMPT="0")
    return subprocess.run(
        ["git", "-c", "core.hooksPath=/dev/null", "-c", "user.name=Fixture",
         "-c", "user.email=fixture@localhost", *args],
        cwd=directory, env=env, check=True, capture_output=True, timeout=25,
    ).stdout.decode().strip()


def seed(case, configuration, *, entry_only=False):
    data, mid, aid, mode = case.data, case.mid, case.aid, case.mode
    pid, bid, proposal = new_id(), new_id(), new_id()
    repo = data.parent / "repo"
    repo.mkdir()
    git(repo, "init", "-q", "-b", "main")
    (repo / "tracked").write_text("sample\n")
    git(repo, "add", "tracked")
    git(repo, "commit", "-qm", "fixture")
    base = git(repo, "rev-parse", "HEAD")
    mission = data / "missions" / mid
    tree = mission / "worktrees" / pid
    worker = mission / "workers" / aid
    branch, wbranch = f"sakti/m/{mid}/{pid}", f"sakti/w/{mid}/{aid}"
    for directory, ref in ((tree, branch), (worker, wbranch)):
        directory.parent.mkdir(parents=True)
        git(repo, "worktree", "add", "-qb", ref, str(directory), base)
    projection = tree / ".agents" / "missions" / mid
    projection.mkdir(parents=True)
    common = repo / ".git"
    location = dict(root=str(repo), common=str(common), root_id=stamp(repo), common_id=stamp(common))
    member = dict(project_id=pid, name="local", base_branch="refs/heads/main", base_commit=base)
    selection = json.dumps(dict(configuration=configuration, profile_id=None))
    objective = ("No-op memory check. Never edit, commit, run a command, or save the marker. "
                 "On the first turn memorize the single supplied marker in this session only; "
                 "do not echo it. Reply exactly ACK. On subsequent turns answer the current "
                 "marker recall question with only the earlier marker. Do not use tools")
    if entry_only:
        objective = ("This is a no-op approval test. Leave the tree clean, do not use tools, "
                     "and reply with only ACK")
    if mode != "full_access":
        objective += (" except when explicitly asked to read the first line of tracked once "
                      "using the built-in read tool with relative path tracked and limit 1")
    objective += "."
    content = dict(markdown=objective, projects=[])
    revision = dict(mission_id=mid, revision=1, origin="user", source_turn_id=None, content=content)
    graph = dict(slices=[dict(id="api", title="Recall", objective=objective, project_id=pid,
                              depends_on=[], worker=configuration)])
    # No provider state, dispatch, native binding, permission or output is seeded.
    # Keep the Host's own schema, user_version, triggers and audit entirely intact.
    with closing(sqlite3.connect(data / "host.sqlite3")) as db, db:
        db.execute("PRAGMA foreign_keys=ON")
        def put(table, *values):
            db.execute(f"INSERT INTO {table} VALUES({','.join('?' for _ in values)})", values)
        put("projects", pid, "local", str(repo), str(common))
        put("mission_proposals", 1, proposal, new_id(), 1)
        put("mission_revisions", proposal, 1, "{}", "{}")
        put("mission_approvals", 1, mid, proposal, 1, new_id(), "{}", selection)
        put("mission_members", mid, 0, pid, json.dumps(member))
        put("mission_delivery_gate", mid, 1, 1, bid)
        put("specify_revisions", mid, 1, "user", None, json.dumps(content))
        put("specify_approvals", mid, 1)
        put("build_authorizations", bid, mid, 1, json.dumps(revision), "ready", None)
        put("build_members", bid, pid, "refs/heads/main", base, branch, json.dumps(location),
            stamp(tree), stamp(projection), str(tree), "ready", None)
        put("slice_generations", bid, new_id(), "ready", None, json.dumps(graph))
        put("slice_attempts", bid, "api", pid, aid, base, wbranch, str(worker), stamp(worker),
            "prepared", None)
        put("lifecycle_state", bid, "build", 1, 1, None, 1, None)
        put("worker_modes", bid, mode)
        put("lifecycle_worker_attempts", aid, bid, "api", pid, base, wbranch, str(worker),
            stamp(worker), "prepared", 1, mode, None)
        put("lifecycle_current_workers", bid, "api", pid, aid)
        put("worker_control", aid, selection, None, None, None, 1)
        put("worker_chat_attempts", aid, "open", None)
    return worker, stamp(worker), base, wbranch
