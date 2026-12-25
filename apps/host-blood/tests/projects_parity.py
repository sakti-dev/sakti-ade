#!/usr/bin/env python3
"""Compare the Blood project registry with the Rust Host over live Iroh.

The original Host answers real HTTP on loopback. The Blood library is reached
through `sakti-iroh-spike LIB --request`, which carries one JSON envelope on
stdin over a real loopback Iroh connection and prints the reply on stdout.

Every fixture is private: isolated Host data directories, real temporary Git
repositories, a Host-written snapshot for reads, and Project-only write fixtures.

    python3 apps/host-blood/tests/projects_parity.py \
        target/debug/sakti-host \
        target/debug/sakti-iroh-spike \
        apps/host-blood/target/libhost_blood.so
"""

import json
import os
import queue
import re
import selectors
import shutil
import signal
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
from contextlib import contextmanager
from pathlib import Path
from urllib.error import HTTPError
from urllib.request import Request, urlopen

PROJECTS = "/v1/projects"
PROJECT_KEYS = {"project_id", "name", "root_path"}
INVALID = "invalid_request"
NO_CHECKOUT = "invalid_checkout"
DB_FILE = "host.sqlite3"
UUID_V4 = re.compile(
    r"\A[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}\Z"
)
START_TIMEOUT = 90.0
STOP_TIMEOUT = 30.0
HTTP_TIMEOUT = 30
PROBE_TIMEOUT = 180


def envelope(method, path, body=None):
    """The request shape the Blood library decodes."""
    return {"method": method, "path": path, "body": body}


# --------------------------------------------------------------------------
# Host process


class RustHost:
    """The original Host, with a private data directory and ephemeral port."""

    def __init__(self, binary, data_dir):
        self.data_dir = Path(data_dir)
        self.data_dir.mkdir(parents=True, exist_ok=True)
        env = {
            **os.environ,
            "SAKTI_HOST_DATA_DIR": str(self.data_dir),
            "SAKTI_HOST_ADDR": "127.0.0.1:0",
        }
        self.process = subprocess.Popen(
            [str(binary)],
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
        )
        self.records = []
        self.lines = queue.Queue()
        self.reader = threading.Thread(target=self._drain, daemon=True)
        self.reader.start()
        try:
            self.address = self._await_start()
        except BaseException:
            self.process.kill()
            self.process.wait()
            raise

    def __enter__(self):
        return self

    def __exit__(self, *error):
        self.stop(strict=error[0] is None)

    def _drain(self):
        for raw in self.process.stderr:
            self.lines.put(raw)

    def tail(self, count=20):
        return "\n".join(self.records[-count:])

    def _await_start(self):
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
                        f"Host exited with {self.process.returncode} before "
                        "announcing an address:\n" + self.tail()
                    )
                continue
            text = raw.decode("utf-8", "replace").strip()
            self.records.append(text)
            try:
                record = json.loads(text)
            except ValueError:
                continue
            fields = record.get("fields") or {}
            if fields.get("event") != "host_started":
                continue
            address = fields.get("address")
            assert isinstance(address, str) and address, text
            return address

    def call(self, exchange):
        return http_call(self.address, exchange)

    def stop(self, strict=True):
        if self.process.poll() is None:
            self.process.send_signal(signal.SIGTERM)
        try:
            code = self.process.wait(timeout=STOP_TIMEOUT)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait()
            raise AssertionError("Host ignored SIGTERM") from None
        self.reader.join(timeout=STOP_TIMEOUT)
        if strict:
            assert code == 0, f"Host exited with {code}:\n" + self.tail()


def http_call(address, exchange):
    """One baseline request against the running Host."""
    method = exchange["method"]
    headers = {}
    data = None
    if method == "POST":
        data = json.dumps(exchange["body"]).encode("utf-8")
        headers["Content-Type"] = "application/json"
    request = Request(
        f"http://{address}{exchange['path']}",
        data=data,
        method=method,
        headers=headers,
    )
    try:
        with urlopen(request, timeout=HTTP_TIMEOUT) as response:
            assert response.headers.get_content_type() == "application/json"
            assert response.headers.get("Cache-Control") == "no-store"
            return response.status, json.load(response)
    except HTTPError as error:
        with error:
            assert error.headers.get_content_type() == "application/json"
            return error.code, json.load(error)


# --------------------------------------------------------------------------
# Blood probe


def probe_call(probe, library, database, exchange):
    """One request through a fresh probe process and the inherited store."""
    env = {**os.environ, "SAKTI_BLOOD_PROJECT_DB": str(database)}
    label = f"{exchange['method']} {exchange['path']}"
    try:
        completed = subprocess.run(
            [str(probe), str(library), "--request"],
            input=json.dumps(exchange).encode("utf-8"),
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            timeout=PROBE_TIMEOUT,
        )
    except subprocess.TimeoutExpired:
        raise AssertionError(f"Iroh probe timed out on {label}") from None
    if completed.returncode != 0:
        detail = completed.stderr.decode("utf-8", "replace").strip()
        raise AssertionError(
            f"Iroh probe failed with {completed.returncode} on {label}:\n{detail}"
        )
    payload = json.loads(completed.stdout)
    assert isinstance(payload, dict), f"{label}: probe printed {payload!r}"
    assert set(payload) == {"status", "body"}, f"{label}: malformed reply {payload}"
    status = payload["status"]
    assert isinstance(status, int) and not isinstance(status, bool), payload
    body = payload["body"]
    assert isinstance(body, dict), f"{label}: body is {body!r}"
    return status, body


# --------------------------------------------------------------------------
# Fixtures


def git_environment(home):
    return {
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "HOME": str(home),
        "LC_ALL": "C",
        "GIT_CONFIG_NOSYSTEM": "1",
        "GIT_CONFIG_GLOBAL": os.devnull,
        "GIT_TERMINAL_PROMPT": "0",
        "GIT_AUTHOR_NAME": "Sakti Parity",
        "GIT_AUTHOR_EMAIL": "parity@example.invalid",
        "GIT_COMMITTER_NAME": "Sakti Parity",
        "GIT_COMMITTER_EMAIL": "parity@example.invalid",
    }


def git(home, *arguments, cwd=None):
    subprocess.run(
        ["git", *arguments],
        cwd=cwd,
        env=git_environment(home),
        check=True,
        capture_output=True,
    )


def make_checkout(home, path, message):
    path.mkdir(parents=True)
    git(home, "init", "-q", "-b", "main", str(path))
    (path / "README.md").write_text(message + "\n", encoding="utf-8")
    git(home, "add", "README.md", cwd=path)
    git(home, "commit", "-q", "-m", message, cwd=path)
    return path


def make_repos(root, home):
    repos = root / "repos"
    repos.mkdir()
    # A directory that is not a Git working tree at all.
    (repos / "plain").mkdir()
    alpha = make_checkout(home, repos / "alpha", "alpha")
    nested = alpha / "nested" / "deeper"
    nested.mkdir(parents=True)
    (nested / "note.txt").write_text("nested\n", encoding="utf-8")
    # A linked worktree shares alpha's private common directory.
    worktree = repos / "alpha-feature"
    git(home, "worktree", "add", "-q", "-b", "feature", str(worktree), cwd=alpha)
    # An independent clone has its own common directory.
    beta = repos / "beta"
    git(home, "clone", "-q", str(alpha), str(beta))
    # A third checkout is registered only once the store already has rows.
    gamma = make_checkout(home, repos / "gamma", "gamma")
    return {
        "alpha": alpha,
        "nested": nested,
        "worktree": worktree,
        "beta": beta,
        "gamma": gamma,
        "plain": repos / "plain",
        "missing": repos / "missing",
    }


def copy_store(source, destination):
    """Snapshot a Host-written data directory for the Blood side."""
    assert (source / DB_FILE).is_file(), f"Host wrote no {DB_FILE} in {source}"
    shutil.copytree(source, destination)
    return destination


def project_rows(database):
    with sqlite3.connect(database) as connection:
        return connection.execute(
            "SELECT project_id, name, root_path FROM projects ORDER BY rowid"
        ).fetchall()


@contextmanager
def iroh_host(probe, library, database, *, fixture=None, plan_env=None):
    env = {**os.environ, "SAKTI_BLOOD_PROJECT_DB": str(database)}
    env.update(plan_env or {})
    if fixture is not None:
        env["SAKTI_BLOOD_CHAT_FIXTURE"] = str(fixture)
    with subprocess.Popen(
        [probe, library, "--serve"],
        env=env,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
    ) as host:
        try:
            with selectors.DefaultSelector() as selector:
                selector.register(host.stdout, selectors.EVENT_READ)
                assert selector.select(timeout=START_TIMEOUT), "Iroh Host did not start"
            startup = json.loads(host.stdout.readline())
            assert startup["event"] == "host_started", startup

            def call(payload):
                reply = subprocess.run(
                    [probe, "--connect", startup["endpoint_id"], startup["address"]],
                    input=payload,
                    stdout=subprocess.PIPE,
                    check=True,
                    timeout=PROBE_TIMEOUT,
                )
                return json.loads(reply.stdout)

            yield call, startup
            host.terminate()
            status = host.wait(timeout=STOP_TIMEOUT)
            assert status == 0, f"Iroh Host exited with {status}"
        finally:
            if host.poll() is None:
                host.kill()


def check_standalone(probe, library, database, checkout):
    list_projects = json.dumps(envelope("GET", PROJECTS)).encode()
    register = json.dumps(
        envelope("POST", PROJECTS, {"path": str(checkout)})
    ).encode()
    with iroh_host(probe, library, database) as (call, _):
        assert call(b"health") == {"protocol_version": 1, "status": "ok"}
        assert call(list_projects) == {"status": 200, "body": {"projects": []}}
        registered = call(register)
        project = registered["body"]
        check("standalone registration", registered["status"], project, 201, None)
        assert project["root_path"] == str(checkout), project
    with iroh_host(probe, library, database) as (call, _):
        assert call(list_projects) == {"status": 200, "body": {"projects": [project]}}
        assert call(register) == {"status": 200, "body": project}


@contextmanager
def iroh_subscription(probe, startup, cursor):
    with subprocess.Popen(
        [probe, "--subscribe", startup["endpoint_id"], startup["address"]],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
    ) as client:
        lines = queue.Queue()

        def drain_frames():
            for line in client.stdout:
                lines.put(line)
            lines.put(b"")

        thread = threading.Thread(target=drain_frames, daemon=True)
        thread.start()
        try:
            client.stdin.write(json.dumps({
                "type": "subscribe", "scope": "plan", "id": "captain",
                "after_seq": cursor,
            }).encode())
            client.stdin.close()

            def receive():
                line = lines.get(timeout=10)
                assert line, "Iroh subscription ended before the expected event"
                return json.loads(line)

            yield receive
        finally:
            if client.poll() is None:
                client.terminate()
            try:
                client.wait(timeout=STOP_TIMEOUT)
            except subprocess.TimeoutExpired:
                client.kill()
                raise
            thread.join(timeout=STOP_TIMEOUT)


def check_subscription(probe, library, database, fixture):
    def activity(seq):
        return {
            "seq": seq, "scope": "plan", "id": "captain", "turn_id": "fixture-turn",
            "ts_ms": seq, "event": {"type": "text_delta", "delta": f"chunk {seq}"},
        }

    def publish(head):
        replacement = fixture.with_suffix(".tmp")
        replacement.write_text(json.dumps([activity(i) for i in range(1, head + 1)]))
        replacement.replace(fixture)

    publish(1)
    with iroh_host(probe, library, database, fixture=fixture) as (call, startup):
        with iroh_subscription(probe, startup, 0) as receive:
            assert receive() == activity(1)
            assert call(b"health") == {"protocol_version": 1, "status": "ok"}
            publish(2)
            last = receive()
            assert last == activity(2)

        publish(4)
        with iroh_subscription(probe, startup, last["seq"]) as receive:
            assert receive() == activity(3)
            assert receive() == activity(4)
            publish(5)
            assert receive() == activity(5)
        with iroh_subscription(probe, startup, 999) as receive:
            resync = receive()
            assert resync["seq"] == 5 and resync["event"]["type"] == "resync_required"


def check_plan(probe, library, database, checkout):
    rewrite = Path(__file__).resolve().parents[1]
    ddl = (rewrite / "src/plan/sqlite.blood").read_text().split('"""', 2)[1]
    with sqlite3.connect(database) as db:
        (trigger,) = db.execute(
            "SELECT sql FROM sqlite_schema WHERE name = 'inherit_worker_permission_mode'"
        ).fetchone()
        db.execute("DROP TRIGGER inherit_worker_permission_mode")
        db.execute(trigger.replace(
            "AFTER INSERT ON lifecycle_state",
            "AFTER INSERT ON lifecycle_state WHEN NOT EXISTS "
            "(SELECT 1 FROM worker_modes WHERE build_id = NEW.build_id)",
        ).replace("ON CONFLICT(build_id) DO NOTHING", ""))
        db.executescript(ddl)
        db.execute("PRAGMA journal_mode=WAL")

    fake = database.parent / "fake-vibe"
    fake.write_text(
        f"#!{sys.executable}\n" +
        """import json, sys
for line in sys.stdin:
    request = json.loads(line)
    method = request["method"]
    result = {
        "initialize": {"protocolVersion": 1},
        "_auth/status": {"authenticated": True, "configError": None},
        "session/new": {"sessionId": "fixture"},
        "session/prompt": {"stopReason": "end_turn"},
    }[method]
    if method == "session/prompt":
        print(json.dumps({"jsonrpc": "2.0", "method": "session/update", "params": {
            "sessionId": "fixture", "update": {"sessionUpdate": "agent_message_chunk",
            "content": {"type": "text", "text": "fixture answer"}}}}), flush=True)
    print(json.dumps({"jsonrpc": "2.0", "id": request["id"], "result": result}), flush=True)
"""
    )
    fake.chmod(0o700)
    env = {
        "SAKTI_BLOOD_PLAN_DB": str(database),
        "SAKTI_BLOOD_VIBE_BIN": str(fake),
        "SAKTI_BLOOD_VIBE_CWD": str(database.parent),
    }
    get = json.dumps(envelope("GET", "/v1/plan")).encode()
    register = json.dumps(envelope("POST", PROJECTS, {"path": str(checkout)})).encode()
    with iroh_host(probe, library, database, plan_env=env) as (call, startup):
        result = call(register)
        assert result["status"] == 201, result
        submit = json.dumps(envelope("POST", "/v1/plan/turns", {
            "request_id": "11111111-1111-4111-8111-111111111111",
            "text": "Plan this Project", "project_ids": [result["body"]["project_id"]],
        })).encode()
        with iroh_subscription(probe, startup, 0) as receive:
            accepted = call(submit)
            assert accepted["status"] == 202, accepted
            assert receive()["event"]["type"] == "turn_started"
            delta = receive()
            assert delta["event"] == {"type": "text_delta", "delta": "fixture answer"}
            terminal = receive()
            assert terminal["event"]["status"] == "completed", terminal
        saved = call(get)["body"]
        assert saved["turns"][0]["assistant_text"] == "fixture answer", saved
        assert call(submit) == {"status": 200, "body": saved["turns"][0]}
    with iroh_host(probe, library, database, plan_env=env) as (call, startup):
        assert call(get) == {"status": 200, "body": saved}
        with iroh_subscription(probe, startup, delta["seq"]) as receive:
            assert receive() == terminal


def project_store(source, destination):
    """Copy the original table definition and Project rows in insertion order."""
    with sqlite3.connect(source) as original, sqlite3.connect(destination) as fixture:
        (schema,) = original.execute(
            "SELECT sql FROM sqlite_schema WHERE type = 'table' AND name = 'projects'"
        ).fetchone()
        fixture.execute(schema)
        fixture.executemany(
            "INSERT INTO projects (project_id, name, root_path, common_dir) "
            "VALUES (?, ?, ?, ?)",
            original.execute(
                "SELECT project_id, name, root_path, common_dir "
                "FROM projects ORDER BY rowid"
            ),
        )
    return destination


# --------------------------------------------------------------------------
# Scenarios


def phase_one_cases(paths):
    """Fresh-store behavior. Each entry is label, envelope, status, error code."""

    def post(path):
        return envelope("POST", PROJECTS, {"path": path})

    return [
        ("list empty", envelope("GET", PROJECTS), 200, None),
        ("malformed empty object", envelope("POST", PROJECTS, {}), 400, INVALID),
        ("malformed path type", envelope("POST", PROJECTS, {"path": 7}), 400, INVALID),
        ("malformed array body", envelope("POST", PROJECTS, []), 400, INVALID),
        ("empty path", post(""), 400, INVALID),
        ("nonabsolute path", post("repos/alpha"), 400, INVALID),
        ("missing checkout", post(str(paths["missing"])), 422, NO_CHECKOUT),
        ("not a checkout", post(str(paths["plain"])), 422, NO_CHECKOUT),
        ("register alpha", post(str(paths["alpha"])), 201, None),
        ("repeat alpha", post(str(paths["alpha"])), 200, None),
        ("nested folder", post(str(paths["nested"])), 200, None),
        ("linked worktree", post(str(paths["worktree"])), 200, None),
        ("independent clone", post(str(paths["beta"])), 201, None),
        ("list projects", envelope("GET", PROJECTS), 200, None),
    ]


def check(label, status, body, expected_status, error_code):
    assert status == expected_status, f"{label}: status {status} != {expected_status}"
    if error_code is not None:
        assert body == {"code": error_code}, f"{label}: error body {body}"
    elif "projects" in body:
        assert set(body) == {"projects"}, f"{label}: list body {body}"
        for project in body["projects"]:
            assert set(project) == PROJECT_KEYS, f"{label}: project {project}"
            assert_project_id(label, project)
    else:
        assert set(body) == PROJECT_KEYS, f"{label}: project {body}"
        assert_project_id(label, body)


def assert_project_id(label, project):
    assert UUID_V4.match(project["project_id"]), f"{label}: id {project['project_id']}"
    assert isinstance(project["name"], str) and project["name"], label
    assert project["root_path"].startswith("/"), f"{label}: {project['root_path']}"


class ProjectIds:
    """Replace random Host-issued UUIDs with stable first-seen placeholders."""

    def __init__(self):
        self.seen = {}

    def body(self, value):
        if isinstance(value, dict):
            return {
                key: self.identifier(entry) if key == "project_id" else self.body(entry)
                for key, entry in value.items()
            }
        if isinstance(value, list):
            return [self.body(entry) for entry in value]
        return value

    def identifier(self, value):
        assert isinstance(value, str) and UUID_V4.match(value), f"bad id {value}"
        return self.seen.setdefault(value, f"project-{len(self.seen) + 1}")


def check_identity(label, results):
    """The same checkout keeps one identity; an independent clone gets its own."""
    first = results["register alpha"][1]["project_id"]
    for alias in ("repeat alpha", "nested folder", "linked worktree"):
        assert results[alias][1]["project_id"] == first, (
            f"{label}: {alias} returned {results[alias][1]['project_id']} != {first}"
        )
    clone = results["independent clone"][1]["project_id"]
    assert clone != first, f"{label}: the clone reused alpha's identity"
    listed = results["list projects"][1]["projects"]
    assert [project["project_id"] for project in listed] == [first, clone], listed


# --------------------------------------------------------------------------
# Run


def run(host_binary, probe_binary, library, root):
    home = root / "home"
    home.mkdir()
    paths = make_repos(root, home)
    cases = phase_one_cases(paths)
    exchanges = {label: exchange for label, exchange, _, _ in cases}

    def call(database, exchange):
        return probe_call(probe_binary, library, database, exchange)

    # The original Host supplies the schema for the empty write fixture.
    empty_dir = root / "host-empty"
    with RustHost(host_binary, empty_dir) as host:
        status, body = host.call(envelope("GET", PROJECTS))
        assert (status, body) == (200, {"projects": []}), f"fresh Host {status} {body}"
    store = project_store(empty_dir / DB_FILE, root / "blood-empty.sqlite3")
    standalone_store = project_store(
        empty_dir / DB_FILE, root / "blood-standalone.sqlite3"
    )
    check_standalone(probe_binary, library, standalone_store, paths["alpha"])
    check_subscription(probe_binary, library, standalone_store, root / "chat.json")
    plan_database = copy_store(empty_dir, root / "blood-plan") / DB_FILE
    check_plan(probe_binary, library, plan_database, paths["alpha"])

    # The baseline: the same scenarios against a second, fresh Host.
    baseline_dir = root / "host-baseline"
    baseline = {}
    with RustHost(host_binary, baseline_dir) as host:
        for label, exchange, expected, code in cases:
            baseline[label] = host.call(exchange)
            check(label, *baseline[label], expected, code)
    # The Blood side gets its own copy of the Host-written store from here on.
    blood_snapshot = copy_store(baseline_dir, root / "blood-snapshot")

    # Phase one: Blood answers the same scenarios from an empty Project table.
    blood = {}
    rust_ids, blood_ids = ProjectIds(), ProjectIds()
    for label, exchange, expected, code in cases:
        blood[label] = call(store, exchange)
        check(label, *blood[label], expected, code)
        assert rust_ids.body(baseline[label][1]) == blood_ids.body(blood[label][1]), (
            f"{label}: Blood {blood[label][1]} != Host {baseline[label][1]}"
        )
    check_identity("Host", baseline)
    check_identity("Blood", blood)
    assert len(project_rows(store)) == 2, project_rows(store)

    # The full Rust snapshot checks read compatibility. The Project-only
    # fixture preserves the same rows and their private common directories.
    rows = [
        {"project_id": project_id, "name": name, "root_path": root_path}
        for project_id, name, root_path in project_rows(baseline_dir / DB_FILE)
    ]
    assert [row["project_id"] for row in rows] == [
        project["project_id"] for project in baseline["list projects"][1]["projects"]
    ], "the Host snapshot and its live listing disagree"

    full_snapshot = blood_snapshot / DB_FILE
    status, listed = call(full_snapshot, envelope("GET", PROJECTS))
    assert (status, listed) == (200, {"projects": rows}), f"snapshot list {listed}"

    shared = project_store(full_snapshot, root / "blood-populated.sqlite3")
    for label, project in (
        ("register alpha", rows[0]),
        ("repeat alpha", rows[0]),
        ("nested folder", rows[0]),
        ("linked worktree", rows[0]),
        ("independent clone", rows[1]),
    ):
        status, body = call(shared, exchanges[label])
        assert (status, body) == (200, project), f"{label} on snapshot: {status} {body}"

    fresh = envelope("POST", PROJECTS, {"path": str(paths["gamma"])})
    status, created = call(shared, fresh)
    assert status == 201, f"new project on snapshot: {status} {created}"
    check("new project", status, created, 201, None)
    assert created["name"] == "gamma", created
    assert created["root_path"] == str(paths["gamma"]), created
    assert created["project_id"] not in {row["project_id"] for row in rows}, created

    expected_rows = [rows[0], rows[1], created]
    # Reopen: the next process must read what this one committed to the file.
    status, reopened = call(shared, envelope("GET", PROJECTS))
    assert (status, reopened) == (200, {"projects": expected_rows}), reopened
    status, repeated = call(shared, fresh)
    assert (status, repeated) == (200, created), f"repeated new project {repeated}"
    status, again = call(shared, envelope("GET", PROJECTS))
    assert (status, again) == (200, {"projects": expected_rows}), again

    # Blood wrote to its own file only; the Host snapshot keeps its two rows.
    assert len(project_rows(shared)) == 3, project_rows(shared)
    host_store = baseline_dir / DB_FILE
    assert len(project_rows(host_store)) == 2, "Blood wrote to the Host store"


def main():
    if len(sys.argv) != 4:
        raise SystemExit(
            "usage: projects_parity.py HOST_BINARY PROBE_BINARY LIBHOST_BLOOD_SO"
        )
    host_binary, probe_binary, library = (Path(arg).resolve() for arg in sys.argv[1:])
    for path in (host_binary, probe_binary, library):
        assert path.is_file(), f"missing {path}"
    root = Path(tempfile.mkdtemp(prefix="sakti-projects-parity-")).resolve()
    try:
        run(host_binary, probe_binary, library, root)
    finally:
        shutil.rmtree(root, ignore_errors=True)
    print("projects parity passed: Host HTTP equals Blood Iroh for every scenario")


if __name__ == "__main__":
    main()
