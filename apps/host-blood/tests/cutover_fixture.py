#!/usr/bin/env python3
"""Disposable Rust-written cutover snapshot and restore verification.

The snapshot contains a real Rust Host data directory plus the owned Git
repositories. It is created through the Rust Host's public HTTP service paths
against a fake ACP provider, then stopped before the SQLite and Git state are
recorded. Adoption and restore always start from copies of that immutable
snapshot.

    python3 cutover_fixture.py create SNAPSHOT_DIR RUST_HOST_BINARY
    python3 cutover_fixture.py adopt SNAPSHOT_DIR TARGET_ROOT
    python3 cutover_fixture.py restore SNAPSHOT_DIR TARGET_ROOT RUST_HOST_BINARY
"""

import hashlib
import json
import os
import queue
import shutil
import signal
import sqlite3
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.request
import uuid
from pathlib import Path

HERE = Path(__file__).resolve().parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

from projects_parity import DB_FILE, git, git_environment, make_checkout

START_TIMEOUT = 120.0
STOP_TIMEOUT = 45.0
HTTP_TIMEOUT = 30.0


def _uuid():
    return str(uuid.uuid4())


def _sha256(path):
    digest = hashlib.sha256()
    with Path(path).open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def _source_release():
    override = os.environ.get("SAKTI_SOURCE_RELEASE")
    if override:
        return override
    result = subprocess.run(
        ["git", "rev-parse", "HEAD"],
        cwd=HERE.parent.parent.parent,
        capture_output=True,
        text=True,
    )
    return result.stdout.strip() if result.returncode == 0 else None


def _fake_acp_source(marker_path, hold_build_leader):
    """A deterministic Vibe ACP peer for the cutover fixture."""
    marker = repr(str(marker_path)) if hold_build_leader else "None"
    return f'''#!{sys.executable}
import json
import os
import socket
import sys
import tomllib
import traceback
from pathlib import Path

marker = {marker}
home = Path(os.environ["VIBE_HOME"])
root = home.parent.parent
error_log = root / "control" / "acp-error.log"
events = root / "control" / "acp-events.ndjson"

def record_failure(kind, error, frames):
    with error_log.open("a") as log:
        traceback.print_exception(kind, error, frames, file=log)

sys.excepthook = record_failure
config = tomllib.loads((home / "config.toml").read_text())
assert config["enabled_tools"] == ["re:^$"] and config["disabled_tools"] == ["*"]
assert not config["enable_connectors"] and not config["enable_mcp"]
assert json.loads(os.environ["VIBE_ENABLED_TOOLS"]) == ["re:^$"]
assert json.loads(os.environ["VIBE_DISABLED_TOOLS"]) == ["*"]
assert os.environ["VIBE_ENABLE_CONNECTORS"] == os.environ["VIBE_ENABLE_MCP"] == "false"
codemode = os.environ.get("SAKTI_VIBE_CODEMODE_ONLY") == "1"
settings = {{"model": "small", "reasoning_effort": "low"}}

def mcp_rpc(method, params):
    sock_path = Path(os.environ["PYTHONPATH"]) / "mcp"
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
        sock.connect(str(sock_path))
        with sock.makefile("rwb", buffering=0) as stream:
            def tx(message):
                stream.write((json.dumps(message) + "\\n").encode())
            tx({{"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {{
                "protocolVersion": "2025-06-18", "capabilities": {{}},
                "clientInfo": {{"name": "sakti-vibe", "version": "1"}}}}}})
            first = json.loads(stream.readline().decode())
            assert first["id"] == 1 and "result" in first, first
            tx({{"jsonrpc": "2.0", "method": "notifications/initialized"}})
            tx({{"jsonrpc": "2.0", "id": 2, "method": method, "params": params}})
            raw = stream.readline()
            return json.loads(raw.decode()) if raw else None

def options():
    return [dict(id=key, type="select", category=key, currentValue=settings[key],
                 options=[dict(value=value, name=value) for value in values])
            for key, values in [("model", ["small", "large"]),
                                ("reasoning_effort", ["low", "high"])]]

def send(frame):
    print(json.dumps(frame), flush=True)

for line in sys.stdin:
    request = json.loads(line)
    method = request.get("method")
    ident = request.get("id")
    if method == "initialize":
        assert request["params"]["clientCapabilities"] == {{}}
        result = {{"protocolVersion": 1,
                   "agentInfo": {{"name": "@mistralai/mistral-vibe", "version": "3.2.1"}},
                   "agentCapabilities": {{"_meta": {{"saktiTools": 1, "saktiVerifySnapshot": 1}}}}}}
    elif method == "_auth/status":
        result = {{"authenticated": True, "configError": None}}
    elif method == "session/new":
        assert request["params"] == {{"cwd": os.getcwd(), "mcpServers": []}}
        if codemode:
            ready = mcp_rpc("_sakti/ready", {{"names": ["sakti_codemode"]}})
            assert ready and "result" in ready, ready
        result = {{"sessionId": "cutover-fixture", "configOptions": options()}}
    elif method == "session/set_config_option":
        settings[request["params"]["configId"]] = request["params"]["value"]
        result = {{"configOptions": options()}}
    elif method == "session/prompt":
        params = request.get("params", {{}})
        joined = "\\n".join(block.get("text", "") for block in params.get("prompt", []))
        with events.open("a") as log:
            log.write(json.dumps({{"pid": os.getpid(), "codemode": codemode,
                                   "prompt": joined[:4096]}}) + "\\n")
        if marker is not None and ("Plan the approved Build" in joined or
                                   "Prepare handoffs for approved Build" in joined):
            Path(marker).parent.mkdir(parents=True, exist_ok=True)
            Path(marker).touch()
            # Hold this Leader graph turn open until the Host is stopped.
            sys.stdin.read()
            sys.exit(0)
        answer = "Fixture reply for the cutover snapshot."
        send({{"jsonrpc": "2.0", "method": "session/update", "params": {{
            "sessionId": "cutover-fixture",
            "update": {{"sessionUpdate": "agent_message_chunk",
                       "content": {{"type": "text", "text": answer}}}}}}}})
        result = {{"stopReason": "end_turn"}}
    else:
        continue
    send({{"jsonrpc": "2.0", "id": ident, "result": result}})
'''


class HostProcess:
    def __init__(self, binary, data_dir, *, acp_bin=None, home=None, log_path=None):
        self.binary = Path(binary)
        self.data_dir = Path(data_dir)
        self.acp_bin = Path(acp_bin) if acp_bin is not None else None
        self.home = Path(home) if home is not None else None
        self.log_path = Path(log_path) if log_path is not None else None
        self.records = []
        self.lines = queue.Queue()
        self.process = None
        self.origin = None
        self.http = urllib.request.build_opener(urllib.request.ProxyHandler({}))

    def start(self):
        env = {**os.environ}
        for key in list(env):
            if key.startswith("SAKTI_BLOOD_") or key.startswith("VIBE_"):
                env.pop(key, None)
        env["SAKTI_HOST_ADDR"] = "127.0.0.1:0"
        env["SAKTI_HOST_DATA_DIR"] = str(self.data_dir)
        if self.acp_bin is not None:
            env["SAKTI_VIBE_ACP_BIN"] = str(self.acp_bin)
        if self.home is not None:
            env["HOME"] = str(self.home)
        self.process = subprocess.Popen(
            [str(self.binary)],
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
        )
        threading.Thread(target=self._drain, daemon=True).start()
        deadline = time.monotonic() + START_TIMEOUT
        while True:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise AssertionError("Host did not announce itself:\n" + self.tail())
            try:
                raw = self.lines.get(timeout=min(remaining, 1.0))
            except queue.Empty:
                if self.process.poll() is not None:
                    raise AssertionError(
                        f"Host exited with {self.process.returncode} before host_started:\n"
                        + self.tail()
                    )
                continue
            if raw is None:
                if self.process.poll() is not None:
                    raise AssertionError(
                        f"Host exited with {self.process.returncode} before host_started:\n"
                        + self.tail()
                    )
                continue
            text = raw.decode("utf-8", "replace").strip()
            self.records.append(text)
            if self.log_path is not None:
                with self.log_path.open("a") as log:
                    log.write(text + "\n")
            try:
                record = json.loads(text)
            except ValueError:
                continue
            if record.get("fields", {}).get("event") == "host_started":
                self.origin = "http://" + record["fields"]["address"]
                return self
        return self

    def _drain(self):
        try:
            for raw in self.process.stderr:
                self.lines.put(raw)
        finally:
            self.lines.put(None)

    def tail(self, count=30):
        return "\n".join(self.records[-count:])

    def call(self, method, path, body=None):
        data = None if body is None else json.dumps(body).encode()
        headers = {"Content-Type": "application/json"} if body is not None else {}
        request = urllib.request.Request(
            self.origin + path, data=data, headers=headers, method=method
        )
        try:
            with self.http.open(request, timeout=HTTP_TIMEOUT) as response:
                raw = response.read()
                status = response.status
        except urllib.error.HTTPError as error:
            raw = error.read()
            status = error.code
        try:
            value = json.loads(raw) if raw else None
        except ValueError:
            raise AssertionError(f"{method} {path}: {status}: {raw!r}\n{self.tail()}")
        return status, value

    def expect(self, method, path, body, status):
        actual, value = self.call(method, path, body)
        assert actual == status, (method, path, actual, status, value, self.tail())
        return value

    def get(self, path):
        return self.expect("GET", path, None, 200)

    def post(self, path, body, status):
        return self.expect("POST", path, body, status)

    def put(self, path, body, status):
        return self.expect("PUT", path, body, status)

    def poll(self, path, ready, *, timeout=60.0, description=None):
        deadline = time.monotonic() + timeout
        while True:
            value = self.get(path)
            if ready(value):
                return value
            if time.monotonic() >= deadline:
                raise AssertionError(
                    f"timed out waiting for {description or path}: {json.dumps(value)}\n{self.tail()}"
                )
            time.sleep(0.05)

    def stop(self, *, strict=True):
        if self.process is None:
            return
        if self.process.poll() is None:
            self.process.send_signal(signal.SIGTERM)
            try:
                self.process.wait(timeout=STOP_TIMEOUT)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait()
                raise AssertionError("Host did not stop after SIGTERM:\n" + self.tail())
        if strict:
            assert self.process.returncode == 0, (
                f"Host exited with {self.process.returncode}:\n{self.tail()}"
            )
        self.process = None

    def __enter__(self):
        return self.start()

    def __exit__(self, kind, value, trace):
        self.stop(strict=kind is None)


def _checkpoint_database(path):
    """Replace a stopped Host database with one self-contained SQLite file."""
    path = Path(path)
    temp = path.with_name(path.name + ".snapshot")
    if temp.exists():
        temp.unlink()
    with sqlite3.connect(path) as source, sqlite3.connect(temp) as target:
        source.backup(target)
        result = target.execute("PRAGMA integrity_check").fetchone()
        assert result == ("ok",), result
        target.execute("PRAGMA journal_mode=DELETE")
    os.replace(temp, path)
    for base in (path, temp):
        for suffix in ("-wal", "-shm", "-journal"):
            extra = Path(str(base) + suffix)
            if extra.exists():
                extra.unlink()


def _rows(database, sql, params=()):
    with sqlite3.connect(f"file:{database}?mode=ro", uri=True) as db:
        db.row_factory = sqlite3.Row
        return [dict(row) for row in db.execute(sql, params)]


def _snapshot_state(database):
    projects = _rows(database, "SELECT project_id,name,root_path,common_dir FROM projects ORDER BY rowid")
    assert len(projects) == 1, projects
    mission = _rows(
        database,
        "SELECT mission_id,proposal_id,revision,conversation_id FROM mission_approvals LIMIT 1",
    )
    assert len(mission) == 1, mission
    mission = mission[0]
    gate = _rows(
        database,
        "SELECT spec_revision,approved_revision,build_id FROM mission_delivery_gate WHERE mission_id=?",
        (mission["mission_id"],),
    )
    assert len(gate) == 1 and gate[0]["build_id"], gate
    gate = gate[0]
    build = _rows(
        database,
        "SELECT build_id,mission_id,revision,state,error FROM build_authorizations WHERE build_id=?",
        (gate["build_id"],),
    )
    assert len(build) == 1, build
    build = build[0]
    members = _rows(
        database,
        "SELECT project_id,base_branch,base_commit,branch,location,path,state FROM build_members WHERE build_id=? ORDER BY project_id",
        (gate["build_id"],),
    )
    assert members and all(row["path"] for row in members), members
    generation = _rows(
        database,
        "SELECT build_id,operation_id,state,error_code,graph FROM slice_generations WHERE build_id=?",
        (gate["build_id"],),
    )
    approval = _rows(
        database,
        "SELECT mission_id,revision FROM specify_approvals WHERE mission_id=? ORDER BY revision DESC LIMIT 1",
        (mission["mission_id"],),
    )
    assert len(approval) == 1, approval
    return {
        "projects": projects,
        "mission": mission,
        "gate": gate,
        "build": build,
        "members": members,
        "generation": generation[0] if generation else None,
        "specification_approval": approval[0],
    }


def _git_refs(repo, branches):
    refs = {}
    for branch in branches:
        ref = "refs/heads/" + branch.removeprefix("refs/heads/")
        result = subprocess.run(
            ["git", "rev-parse", "--verify", ref],
            cwd=repo,
            env=git_environment(repo.parent),
            capture_output=True,
            text=True,
        )
        if result.returncode == 0:
            refs[ref] = result.stdout.strip()
    return refs


def _snapshot_manifest(snapshot_dir, template, state, rust_binary, release):
    database = template / "data" / DB_FILE
    project = state["projects"][0]
    repo = Path(project["root_path"])
    base_branch = state["members"][0]["base_branch"]
    build_branch = state["members"][0]["branch"]
    worktree = Path(state["members"][0]["path"])
    refs = _git_refs(repo, [base_branch, build_branch])
    worktree_head = git(repo.parent, "rev-parse", "HEAD", cwd=worktree)
    worktree_branch = git(repo.parent, "rev-parse", "--abbrev-ref", "HEAD", cwd=worktree)
    repo_head = git(repo.parent, "rev-parse", "HEAD", cwd=repo)
    assert repo_head == state["members"][0]["base_commit"], (repo_head, state["members"])
    expected_ref = "refs/heads/" + build_branch
    assert refs[expected_ref] == worktree_head, (refs, worktree_head)
    assert worktree_branch == build_branch, (worktree_branch, build_branch)
    subprocess.run(
        ["git", "merge-base", "--is-ancestor", state["members"][0]["base_commit"], worktree_head],
        cwd=repo,
        env=git_environment(repo.parent),
        check=True,
    )
    assert worktree.is_dir(), worktree
    dirty = git(repo.parent, "status", "--porcelain", cwd=worktree)
    assert dirty == "", dirty
    return {
        "schema": 1,
        "source_release": release,
        "source_root": str(template.resolve()),
        "rust_binary": str(Path(rust_binary).resolve()),
        "rust_binary_sha256": _sha256(rust_binary),
        "database_sha256": _sha256(database),
        "ids": {
            "project_id": project["project_id"],
            "mission_id": state["mission"]["mission_id"],
            "proposal_id": state["mission"]["proposal_id"],
            "conversation_id": state["mission"]["conversation_id"],
            "specification_revision": state["specification_approval"]["revision"],
            "build_id": state["build"]["build_id"],
            "build_state": state["build"]["state"],
            "build_member_state": state["members"][0]["state"],
            "build_branch": build_branch,
            "slice_generation_state": (
                state["generation"]["state"] if state["generation"] else None
            ),
            "slice_generation_error": (
                state["generation"]["error_code"] if state["generation"] else None
            ),
        },
        "oids": {
            "project_head": repo_head,
            "base_commit": state["members"][0]["base_commit"],
            "build_branch_ref": expected_ref,
            "build_branch_oid": refs[expected_ref],
            "worktree_head": worktree_head,
        },
        "paths": {
            "project_root": project["root_path"],
            "common_dir": project["common_dir"],
            "worktree": str(worktree),
            "data_dir": str((template / "data").resolve()),
        },
    }


def create_snapshot(rust_binary, snapshot_dir, *, release=None):
    """Create a Rust-written active/interrupted Mission Build snapshot."""
    rust_binary = Path(rust_binary).resolve()
    snapshot_dir = Path(snapshot_dir).resolve()
    if snapshot_dir.exists():
        raise FileExistsError(snapshot_dir)
    snapshot_dir.mkdir(parents=True)
    template = snapshot_dir / "template"
    control = template / "control"
    data = template / "data"
    workspace = template / "workspace"
    home = control / "home"
    for directory in (control, workspace, home):
        directory.mkdir(parents=True, mode=0o700)
    repo = make_checkout(home, workspace / "app", "cutover fixture baseline")
    (repo / "NOTES.md").write_text("cutover fixture repository\n")
    git(home, "add", "NOTES.md", cwd=repo)
    git(home, "commit", "-qm", "add fixture notes", cwd=repo)
    base_commit = git(home, "rev-parse", "HEAD", cwd=repo)

    marker = control / "build-leader-reached"
    acp = control / "vibe-acp"
    acp.write_text(_fake_acp_source(marker, hold_build_leader=True))
    acp.chmod(0o700)
    log_path = snapshot_dir / "source-host.ndjson"

    with HostProcess(
        rust_binary,
        data,
        acp_bin=acp,
        home=home,
        log_path=log_path,
    ) as host:
        project = host.post("/v1/projects", {"path": str(repo)}, 201)
        project_id = project["project_id"]

        plan_request = _uuid()
        plan_body = {
            "request_id": plan_request,
            "text": "Plan the cutover fixture Mission",
            "project_ids": [project_id],
        }
        host.post("/v1/plan/turns", plan_body, 202)
        host.poll(
            "/v1/plan",
            lambda snapshot: any(
                turn["request_id"] == plan_request
                and turn["status"] in ("completed", "failed", "interrupted")
                for turn in snapshot["turns"]
            ),
            description="Plan turn",
        )
        plan_snapshot = host.get("/v1/plan")
        plan_turn = next(
            turn for turn in plan_snapshot["turns"] if turn["request_id"] == plan_request
        )
        assert plan_turn["status"] == "completed", plan_turn

        proposal_request = _uuid()
        proposal_body = {
            "request_id": proposal_request,
            "origin_request_id": plan_request,
            "input": {
                "brief": {
                    "title": "Cutover fixture Mission",
                    "objective": "Exercise the packaged cutover fixture.",
                    "constraints": ["Use only disposable data."],
                    "acceptance_criteria": ["The restored Build reads cleanly."],
                    "exploration_ids": [],
                },
                "projects": [
                    {"project_id": project_id, "base_branch": "refs/heads/main"}
                ],
                "leader_selection": None,
            },
        }
        proposal = host.post("/v1/mission-proposals", proposal_body, 201)
        assert proposal["projects"][0]["base_commit"] == base_commit, proposal

        leader_selection = {
            "configuration": {"agent_id": "mistral-vibe", "model": None, "options": {}},
            "profile_id": None,
        }
        approval = host.post(
            f"/v1/mission-proposals/{proposal['proposal_id']}/approval",
            {"revision": 1, "leader_selection": leader_selection, "permission_mode": "accept_edits"},
            201,
        )
        mission = approval["mission"]
        mission_id = mission["mission_id"]
        host.poll(
            f"/v1/missions/{mission_id}",
            lambda detail: detail["leader_attempt"]["status"] == "completed",
            description="Specify kickoff",
        )

        save = host.put(
            f"/v1/missions/{mission_id}/specification",
            {
                "request_id": _uuid(),
                "expected_revision": 0,
                "content": {
                    "markdown": "# Cutover fixture\n\nVerify the restored Build and Mission.\n",
                    "projects": [
                        {
                            "project_id": project_id,
                            "markdown": "Append one line to NOTES.md.\n",
                        }
                    ],
                },
            },
            201,
        )
        assert save["revision"] == 1, save
        approved = host.post(
            f"/v1/missions/{mission_id}/specification/approval",
            {"request_id": _uuid(), "revision": 1},
            200,
        )
        assert approved["revision"] == 1, approved

        preview = host.get(f"/v1/missions/{mission_id}/build-preview")
        assert preview["specification"]["revision"] == 1, preview
        build = host.post(
            f"/v1/missions/{mission_id}/build",
            {
                "request_id": _uuid(),
                "specification_revision": 1,
                "projects": preview["projects"],
            },
            202,
        )
        build_id = build["build_id"]
        ready = host.poll(
            f"/v1/missions/{mission_id}/build",
            lambda value: value["build_id"] == build_id
            and value["status"] == "ready"
            and all(member["status"] == "ready" for member in value["projects"]),
            description="Build worktrees ready",
        )
        assert ready["projects"][0]["path"], ready
        deadline = time.monotonic() + 30.0
        while not marker.exists():
            assert time.monotonic() < deadline, "Build Leader graph turn never started"
            time.sleep(0.05)
        # Stop the writer while the Build Leader graph turn is active. Shutdown
        # settles it as interrupted and releases the data lock.
        host.stop(strict=True)

    _checkpoint_database(data / DB_FILE)
    state = _snapshot_state(data / DB_FILE)
    manifest = _snapshot_manifest(
        snapshot_dir, template, state, rust_binary, release or _source_release()
    )
    # Snapshot invariants: approved specification and stopped-writer Build state.
    assert manifest["ids"]["build_state"] == "ready", manifest["ids"]
    assert manifest["ids"]["slice_generation_state"] in ("interrupted", "planning"), manifest["ids"]
    assert manifest["oids"]["build_branch_oid"] == manifest["oids"]["worktree_head"], manifest["oids"]
    (snapshot_dir / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
    return manifest


def load_snapshot(snapshot_dir):
    snapshot_dir = Path(snapshot_dir).resolve()
    manifest = json.loads((snapshot_dir / "manifest.json").read_text())
    template = snapshot_dir / "template"
    assert template.is_dir(), template
    return snapshot_dir, template, manifest


def clone_snapshot(snapshot_dir, target_root):
    """Copy the immutable snapshot into a fresh disposable root and relocate it."""
    snapshot_dir, template, manifest = load_snapshot(snapshot_dir)
    target_root = Path(target_root).resolve()
    if target_root.exists():
        raise FileExistsError(target_root)
    target_root.mkdir(parents=True)
    shutil.copytree(template, target_root / "template", symlinks=True)
    # The copy lives under template/ so the manifest's old absolute prefix is
    # exactly the copied template root. Move it up to the requested root.
    copied = target_root / "template"
    old_root = str(template.resolve())
    new_root = str(target_root)
    relocated = target_root
    # Relocate every regular text file that embeds the snapshot root (Git
    # worktree links, reservation receipts, and related Host state files).
    old_bytes = old_root.encode()
    new_bytes = new_root.encode()
    for path in sorted(copied.rglob("*")):
        if not path.is_file() or path.is_symlink():
            continue
        relative = path.relative_to(copied)
        parts = relative.parts
        if ".git" in parts and "objects" in parts:
            continue
        if path.suffix in (".pack", ".idx", ".sqlite3", ".sqlite3-wal", ".sqlite3-shm"):
            continue
        if path.name == DB_FILE:
            continue
        try:
            data = path.read_bytes()
        except OSError:
            continue
        if old_bytes not in data:
            continue
        try:
            data.decode("utf-8")
        except UnicodeDecodeError:
            continue
        path.write_bytes(data.replace(old_bytes, new_bytes))
    # Move the relocated tree into the requested root.
    staging = target_root / ".staging"
    staging.mkdir()
    shutil.move(str(copied / "data"), str(staging / "data"))
    shutil.move(str(copied / "workspace"), str(staging / "workspace"))
    shutil.move(str(copied / "control"), str(staging / "control"))
    copied.rmdir()
    for name in ("data", "workspace", "control"):
        shutil.move(str(staging / name), str(relocated / name))
    staging.rmdir()

    database = relocated / "data" / DB_FILE
    _relocate_database(database, old_root, new_root)
    _relocate_receipts(relocated)
    _relocate_host_identities(relocated)
    _repair_git_worktrees(relocated, manifest)

    result = dict(manifest)
    result["snapshot_dir"] = str(snapshot_dir)
    result["root"] = new_root
    result["data_dir"] = str(relocated / "data")
    result["workspace"] = str(relocated / "workspace")
    result["project_root"] = str(relocated / "workspace" / "app")
    result["worktree"] = str(
        relocated
        / "data"
        / "missions"
        / manifest["ids"]["mission_id"]
        / "worktrees"
        / manifest["ids"]["project_id"]
    )
    result["database"] = str(database)
    result["source_paths"] = manifest["paths"]
    result["paths"] = {
        "project_root": result["project_root"],
        "common_dir": str(relocated / "workspace" / "app" / ".git"),
        "worktree": result["worktree"],
        "data_dir": result["data_dir"],
    }
    return result


def _dir_identity(path):
    metadata = Path(path).stat()
    return f"{metadata.st_dev}:{metadata.st_ino}"


def _relocate_database(database, old_root, new_root):
    with sqlite3.connect(database) as db:
        db.row_factory = sqlite3.Row
        tables = [
            row[0]
            for row in db.execute(
                "SELECT name FROM sqlite_schema WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name"
            )
        ]
        for table in tables:
            quoted_table = '"' + table.replace('"', '""') + '"'
            columns = [
                row[1]
                for row in db.execute(f"PRAGMA table_info({quoted_table})")
                if (row[2] or "").upper() in ("TEXT", "BLOB")
            ]
            for column in columns:
                quoted = '"' + column.replace('"', '""') + '"'
                db.execute(
                    f"UPDATE {quoted_table} SET {quoted}=replace(CAST({quoted} AS TEXT), ?, ?) "
                    f"WHERE instr(CAST({quoted} AS TEXT), ?) > 0",
                    (old_root, new_root, old_root),
                )
        # Filesystem directory identities are part of the Host's ownership
        # proofs. A fresh root necessarily has new inodes, so bind the copied
        # directories into the restored copies of those same proofs.
        projects = {}
        for row in db.execute("SELECT project_id, root_path, common_dir FROM projects"):
            root_id = _dir_identity(row["root_path"])
            common_id = _dir_identity(row["common_dir"])
            projects[row["project_id"]] = (root_id, common_id)
        members = list(
            db.execute("SELECT build_id, project_id, location, path FROM build_members")
        )
        for row in members:
            identity = projects.get(row["project_id"])
            if not identity:
                continue
            location = json.loads(row["location"])
            location["root_id"], location["common_id"] = identity
            directory_id = _dir_identity(row["path"])
            db.execute(
                "UPDATE build_members SET location=?, directory_id=? "
                "WHERE build_id=? AND project_id=?",
                (
                    json.dumps(location, separators=(",", ":")),
                    directory_id,
                    row["build_id"],
                    row["project_id"],
                ),
            )
        db.commit()


def _relocate_host_identities(root):
    data_dir = root / "data"
    owner_path = data_dir / "acp-scopes" / "owner"
    if owner_path.is_file():
        owner = json.loads(owner_path.read_text())
        metadata = data_dir.stat()
        owner["dev"] = metadata.st_dev
        owner["ino"] = metadata.st_ino
        owner_path.write_text(json.dumps(owner, separators=(",", ":")))
        owner_path.chmod(0o600)


def _relocate_receipts(root):
    database = root / "data" / DB_FILE
    with sqlite3.connect(f"file:{database}?mode=ro", uri=True) as db:
        db.row_factory = sqlite3.Row
        projects = {
            row["project_id"]: (
                _dir_identity(row["root_path"]),
                _dir_identity(row["common_dir"]),
            )
            for row in db.execute("SELECT project_id, root_path, common_dir FROM projects")
        }
    for receipt in sorted((root / "data" / "missions").glob("*/specify-reservations/*")):
        if not receipt.is_file():
            continue
        reservation = json.loads(receipt.read_text())
        identity = projects.get(reservation["project"])
        if identity:
            reservation["location"]["root_id"], reservation["location"]["common_id"] = identity
        worktree = (
            root
            / "data"
            / "missions"
            / reservation["mission"]
            / "worktrees"
            / reservation["project"]
        )
        if worktree.is_dir():
            reservation["directory"] = _dir_identity(worktree)
        receipt.write_text(json.dumps(reservation, separators=(",", ":")))
        receipt.chmod(0o600)


def _repair_git_worktrees(root, manifest):
    repo = root / "workspace" / "app"
    acl_environment = git_environment(root / "control" / "home")
    # Rewrite links in copied worktree pointers/administrative files, then let
    # Git validate the repaired worktree relations.
    for worktree in sorted((root / "data" / "missions").glob("*/worktrees/*")):
        result = subprocess.run(
            ["git", "rev-parse", "HEAD"],
            cwd=worktree,
            env=acl_environment,
            capture_output=True,
            text=True,
        )
        assert result.returncode == 0, (worktree, result.stderr)
    listed = subprocess.run(
        ["git", "worktree", "list", "--porcelain"],
        cwd=repo,
        env=acl_environment,
        capture_output=True,
        text=True,
        check=True,
    ).stdout
    worktree = Path(
        root
        / "data"
        / "missions"
        / manifest["ids"]["mission_id"]
        / "worktrees"
        / manifest["ids"]["project_id"]
    )
    assert str(worktree) in listed, listed


def snapshot_unchanged(snapshot_dir):
    """Verify the immutable snapshot still matches its creation digest/refs."""
    snapshot_dir, template, manifest = load_snapshot(snapshot_dir)
    assert _sha256(template / "data" / DB_FILE) == manifest["database_sha256"]
    source_project = template / "workspace" / "app"
    head = git(template / "control" / "home", "rev-parse", "HEAD", cwd=source_project)
    assert head == manifest["oids"]["project_head"], (head, manifest["oids"])
    ref = git(
        template / "control" / "home",
        "rev-parse",
        "--verify",
        manifest["oids"]["build_branch_ref"],
        cwd=source_project,
    )
    assert ref == manifest["oids"]["build_branch_oid"], (ref, manifest["oids"])
    return manifest


def restore_snapshot(snapshot_dir, target_root, rust_binary):
    """Restore into a fresh root and prove Rust can reopen/operate the Mission."""
    snapshot_dir, _, manifest = load_snapshot(snapshot_dir)
    target = clone_snapshot(snapshot_dir, target_root)
    root = Path(target["root"])
    control = root / "control"
    acp = control / "restore-vibe-acp"
    acp.write_text(_fake_acp_source(control / "unused-marker", hold_build_leader=False))
    acp.chmod(0o700)
    mission_id = target["ids"]["mission_id"]
    build_id = target["ids"]["build_id"]
    project_id = target["ids"]["project_id"]
    worktree = Path(target["worktree"])
    with HostProcess(
        rust_binary,
        Path(target["data_dir"]),
        acp_bin=acp,
        home=control / "home",
        log_path=root / "restore-host.ndjson",
    ) as host:
        mission = host.get(f"/v1/missions/{mission_id}")
        assert mission["mission_id"] == mission_id, mission
        assert mission["brief"]["title"] == "Cutover fixture Mission", mission
        assert mission["projects"][0]["base_commit"] == target["oids"]["base_commit"], mission

        build = host.poll(
            f"/v1/missions/{mission_id}/build",
            lambda value: value["build_id"] == build_id
            and value["status"] == target["ids"]["build_state"]
            and all(member["status"] == "ready" for member in value["projects"]),
            description="restored Build audit",
        )
        assert build["build_id"] == build_id, build
        assert build["status"] == target["ids"]["build_state"], build
        member = build["projects"][0]
        assert member["project_id"] == project_id, member
        assert Path(member["path"]) == worktree, (member, worktree)
        assert member["base_commit"] == target["oids"]["base_commit"], member
        heads = git(control / "home", "rev-parse", "HEAD", cwd=worktree)
        assert heads == target["oids"]["worktree_head"], (heads, target["oids"])
        branches = git(control / "home", "rev-parse", "--abbrev-ref", "HEAD", cwd=worktree)
        assert branches == target["ids"]["build_branch"], (branches, target["ids"])
        assert member["branch"] == target["ids"]["build_branch"], member

        diff_path = f"/v1/missions/{mission_id}/projects/{project_id}/diff"
        deadline = time.monotonic() + 15
        while True:
            status, diff = host.call("GET", diff_path)
            if status == 200:
                break
            # Rust can serve the saved Build row while startup recovery is
            # still reattaching the worktree used by the diff route.
            assert status == 409 and diff == {"code": "worktree_not_ready"}, (
                diff_path, status, diff, host.tail(),
            )
            assert time.monotonic() < deadline, (diff_path, diff, host.tail())
            time.sleep(0.05)
        assert diff["base_commit"] == target["oids"]["base_commit"], diff
        assert diff["head_commit"] == target["oids"]["worktree_head"], diff

        lifecycle = host.get(f"/v1/missions/{mission_id}/lifecycle")
        assert lifecycle["build"]["build_id"] == build_id, lifecycle
        assert lifecycle["phase"] == "build", lifecycle

        resume_request = _uuid()
        resumed = host.post(
            f"/v1/missions/{mission_id}/resume-all",
            {"request_id": resume_request},
            202,
        )
        assert resumed == {"request_id": resume_request}, resumed
        retried_status, retried = host.call(
            "POST",
            f"/v1/missions/{mission_id}/build/retry",
            {"request_id": _uuid(), "expected_build_id": build_id},
        )
        assert retried_status == 409 and retried == {"code": "build_in_progress"}, (
            retried_status,
            retried,
        )

    snapshot_unchanged(snapshot_dir)
    return {
        "snapshot": str(snapshot_dir),
        "root": str(root),
        "mission_id": mission_id,
        "build_id": build_id,
        "project_id": project_id,
        "build_status": build["status"],
        "worktree": str(worktree),
        "worktree_head": target["oids"]["worktree_head"],
        "lifecycle": lifecycle,
        "resumed_request_id": resume_request,
    }


def adopt_copy(snapshot_dir, target_root):
    """Prepare a fresh adoption root for the packaged Blood Host."""
    target = clone_snapshot(snapshot_dir, target_root)
    snapshot_unchanged(snapshot_dir)
    return target


def main(arguments):
    if not arguments:
        raise SystemExit(__doc__.strip())
    command, *rest = arguments
    if command == "create" and len(rest) == 2:
        snapshot_dir, rust = map(Path, rest)
        manifest = create_snapshot(rust.resolve(), snapshot_dir.resolve())
        print(json.dumps(manifest, indent=2))
    elif command == "adopt" and len(rest) == 2:
        snapshot_dir, target = map(Path, rest)
        print(json.dumps(adopt_copy(snapshot_dir.resolve(), target.resolve()), indent=2))
    elif command == "restore" and len(rest) == 3:
        snapshot_dir, target, rust = map(Path, rest)
        print(json.dumps(restore_snapshot(snapshot_dir.resolve(), target.resolve(), rust.resolve()), indent=2))
    else:
        raise SystemExit(__doc__.strip())


if __name__ == "__main__":
    main(sys.argv[1:])
