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
from contextlib import ExitStack, contextmanager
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
        while not self.lines.empty():
            self.records.append(self.lines.get_nowait().decode("utf-8", "replace").strip())
        if strict:
            assert code == 0, f"Host exited with {code}:\n" + self.tail()


def http_call(address, exchange):
    """One baseline request against the running Host."""
    method = exchange["method"]
    headers = {}
    data = None
    if method in {"POST", "PUT", "PATCH"}:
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
    result = subprocess.run(
        ["git", *arguments],
        cwd=cwd,
        env=git_environment(home),
        check=True,
        capture_output=True,
    )
    return result.stdout.decode().strip()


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


def sqlite_snapshot(source, destination):
    """Clone one committed SQLite state through the online backup API."""
    destination.parent.mkdir(parents=True, exist_ok=True)
    with sqlite3.connect(source) as original, sqlite3.connect(destination) as clone:
        original.backup(clone)
    return destination


def project_rows(database):
    with sqlite3.connect(database) as connection:
        return connection.execute(
            "SELECT project_id, name, root_path FROM projects ORDER BY rowid"
        ).fetchall()


@contextmanager
def iroh_host(probe, library, database, *, fixture=None, plan_env=None, crash=False, packaged=None):
    env = {**os.environ, "SAKTI_BLOOD_PROJECT_DB": str(database)}
    env.pop("SAKTI_BLOOD_ONBOARDING_FIXTURE_DRAFT", None)
    env.update(plan_env or {})
    if fixture is not None:
        env["SAKTI_BLOOD_CHAT_FIXTURE"] = str(fixture)
    command = [probe, library, "--serve"]
    if packaged is not None:
        command = [packaged, "--data-dir", database.parent]
        for key in ("PROJECT_DB", "PLAN_DB", "DATA_DIR", "SPECIFY", "BUILD",
                    "MULTI_PROJECT", "VERIFY", "CODEMODE_HELPER"):
            env.pop(f"SAKTI_BLOOD_{key}", None)
    with subprocess.Popen(
        command,
        env=env,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
    ) as host:
        try:
            with selectors.DefaultSelector() as selector:
                selector.register(host.stdout, selectors.EVENT_READ)
                assert selector.select(timeout=START_TIMEOUT), "Iroh Host did not start"
            line = host.stdout.readline()
            assert line, f"Iroh Host exited before startup: {host.wait(timeout=STOP_TIMEOUT)}"
            startup = json.loads(line)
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
            if crash:
                host.kill()
            else:
                host.terminate()
            status = host.wait(timeout=STOP_TIMEOUT)
            assert status == (-signal.SIGKILL if crash else 0), f"Iroh Host exited with {status}"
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
def iroh_subscription(probe, startup, cursor, *, scope="plan", conversation="captain", timeout=10):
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
                "type": "subscribe", "scope": scope, "id": conversation,
                "after_seq": cursor,
            }).encode())
            client.stdin.close()

            def receive():
                line = lines.get(timeout=timeout)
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


@contextmanager
def delivery_activity(probe, startup, cursor=0, **scope):
    with ExitStack() as streams:
        receive = streams.enter_context(iroh_subscription(probe, startup, cursor, **scope))

        def next_event():
            nonlocal receive, cursor
            frame = receive()
            for _ in range(5):
                if frame != {"error": "stream_unavailable"}:
                    break
                streams.close()
                receive = streams.enter_context(iroh_subscription(probe, startup, cursor, **scope))
                frame = receive()
            assert "event" in frame and frame["seq"] > cursor, frame
            cursor = frame["seq"]
            return frame

        yield next_event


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


def plan_schema_statements():
    """The Blood-owned DDL the Host migration must apply, from its own source."""
    source = (Path(__file__).resolve().parents[1] / "src/captain/sqlite.blood").read_text()
    statements = {}
    for statement in source.split('"""', 2)[1].split(";"):
        statement = " ".join(statement.split())
        if statement.startswith("CREATE TABLE IF NOT EXISTS "):
            statements[statement.split()[5]] = statement.replace(
                "IF NOT EXISTS ", ""
            )
    assert statements, "PLAN_SQLITE_SCHEMA declares no tables"
    return statements


def check_migrated_schema(database):
    """The Host's migration, not this harness, prepares the Blood Plan writer."""
    with sqlite3.connect(database) as db:
        (trigger,) = db.execute(
            "SELECT sql FROM sqlite_schema WHERE name = 'inherit_worker_permission_mode'"
        ).fetchone()
        assert "ON CONFLICT" not in trigger, trigger
        assert (
            "WHEN NOT EXISTS (SELECT 1 FROM worker_modes WHERE build_id = NEW.build_id)"
            in trigger
        ), trigger
        for name, expected in plan_schema_statements().items():
            (actual,) = db.execute(
                "SELECT sql FROM sqlite_schema WHERE type = 'table' AND name = ?",
                (name,),
            ).fetchone()
            assert " ".join(actual.split()) == expected, (actual, expected)


def make_fake_vibe(directory):
    fake = directory / "fake-vibe"
    fake.write_text(
        f"#!{sys.executable}\n" +
        """import json, sys
from pathlib import Path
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
        if Path(__file__).with_name("hold-prompt").exists():
            sys.stdin.readline()
            break
        script = Path(__file__).with_name("codemode.js")
        if script.exists() and Path(__file__).with_name("bound-codemode").exists():
            transport = request["params"]["_meta"]["saktiTools"]
            def rpc(method, call_id, arguments):
                print(json.dumps({"jsonrpc": "2.0", "method": method, "id": call_id,
                                  "params": arguments}), flush=True)
                reply = json.loads(sys.stdin.readline())
                assert reply["id"] == call_id, reply
                return reply
            scope = {"sessionId": "fixture", "binding": transport["binding"]}
            stale = rpc(transport["list"], "stale", {**scope, "binding": "stale"})
            assert stale["error"]["code"] == -32010, stale
            found = rpc(transport["list"], "discovery", scope)
            assert found["result"]["tools"][0]["name"] == "sakti_codemode", found
            reply = rpc(transport["call"], "review", {
                **scope, "name": "sakti_codemode", "arguments": {"code": script.read_text()},
            })
            assert not reply["result"]["isError"], reply
            Path(__file__).with_name("bound-result.json").write_text(reply["result"]["content"][0]["text"])
        elif script.exists():
            print(json.dumps({"jsonrpc": "2.0", "method": "_sakti/codemode", "params": {
                "sessionId": "fixture", "code": script.read_text()}}), flush=True)
    print(json.dumps({"jsonrpc": "2.0", "id": request["id"], "result": result}), flush=True)
"""
    )
    fake.chmod(0o700)
    return fake


def check_plan(probe, library, database, checkout):
    check_migrated_schema(database)
    with sqlite3.connect(database) as db:
        db.execute("PRAGMA journal_mode=WAL")
    fake = make_fake_vibe(database.parent)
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

    # A Host that stops mid-turn leaves a running row. The next start must
    # interrupt it, keep its committed partial text, and append its terminal event.
    recovered_id = "22222222-2222-4222-8222-222222222222"
    with sqlite3.connect(database) as db:
        (selection,) = db.execute(
            "SELECT effective_selection_json FROM plan_turn_selections "
            "WHERE request_id = (SELECT request_id FROM plan_turns ORDER BY sequence LIMIT 1)"
        ).fetchone()
        assert selection, "the accepted turn stored no effective selection"
        db.execute(
            "INSERT INTO plan_turns(request_id,status,user_text,assistant_text) "
            "VALUES(?,?,?,?)",
            (recovered_id, "running", "Recover this turn", "partial answer"),
        )
        db.execute(
            "INSERT INTO plan_turn_selections(request_id,requested_selection_json,"
            "effective_selection_json) VALUES(?,NULL,?)",
            (recovered_id, selection),
        )
    with iroh_host(probe, library, database, plan_env=env) as (call, startup):
        recovered = call(get)["body"]
        turns = {turn["request_id"]: turn for turn in recovered["turns"]}
        saved_id = saved["turns"][0]["request_id"]
        assert turns[saved_id] == saved["turns"][0], turns
        interrupted = turns[recovered_id]
        assert interrupted["user_text"] == "Recover this turn", interrupted
        assert interrupted["assistant_text"] == "partial answer", interrupted
        assert interrupted["status"] == "interrupted", interrupted
        assert interrupted["error_code"] == "host_interrupted", interrupted
        assert recovered["cursor"] == saved["cursor"] + 1, recovered
        with iroh_subscription(probe, startup, saved["cursor"]) as receive:
            event = receive()
        assert event["seq"] == saved["cursor"] + 1, event
        assert event["turn_id"] == recovered_id, event
        assert event["event"] == {
            "type": "turn_finished",
            "status": "interrupted",
            "error": "host_interrupted",
        }, event

    with iroh_host(probe, library, database, plan_env=env) as (call, _):
        assert call(get)["body"] == recovered, "repeated startup changed the recovered turn"


# Onboarding coverage uses a separate Host and repository fixture.
def check_onboarding(probe, library, database, checkout, home):
    from plan_to_delivery import write_fixture_web_helper

    with sqlite3.connect(database) as db:
        db.execute("PRAGMA journal_mode=WAL")
    git(home, "config", "user.name", "Sakti Fixture", cwd=checkout)
    git(home, "config", "user.email", "fixture@example.invalid", cwd=checkout)
    original = (checkout / "README.md").read_text()
    fake = make_fake_vibe(database.parent)
    env = {
        "SAKTI_BLOOD_PLAN_DB": str(database),
        "SAKTI_BLOOD_VIBE_BIN": str(fake),
        "SAKTI_BLOOD_VIBE_CWD": str(database.parent),
        "SAKTI_BLOOD_DATA_DIR": str(database.parent),
        "SAKTI_BLOOD_CODEMODE_HELPER": str(library.with_name("sakti-psychoscript-helper")),
        "SAKTI_BLOOD_WEB_FETCH_HELPER": write_fixture_web_helper(database.parent),
    }

    def payload(method, path, body=None):
        return json.dumps(envelope(method, path, body)).encode()

    def expect(reply, status):
        assert reply["status"] == status, reply
        return reply["body"]

    first_id = "11111111-1111-4111-8111-111111111111"
    second_id = "22222222-2222-4222-8222-222222222222"
    hold = fake.with_name("hold-prompt")
    hold.touch()
    with iroh_host(probe, library, database, plan_env=env, crash=True) as (call, startup):
        project = expect(call(payload("POST", PROJECTS, {"path": str(checkout)})), 201)
        prepare = payload("POST", f"/v1/projects/{project['project_id']}/onboarding", {
            "action": "prepare", "permission_mode": "ask_for_approval",
        })
        session = expect(call(prepare), 200)
        assert expect(call(prepare), 200) == session
        mission = session["mission_id"]
        draft = database.parent / "onboarding-worktrees" / mission
        assert draft.is_dir(), draft
        assert git(home, "rev-parse", "HEAD", cwd=draft) == git(home, "rev-parse", "HEAD", cwd=checkout)
        route = f"/v1/missions/{mission}/onboarding"
        mission_path = f"/v1/missions/{mission}"
        mission_view = expect(call(payload("GET", mission_path)), 200)
        assert mission_view["workflow"] == "onboarding"
        assert mission_view["phase"] == "onboarding"

        with iroh_subscription(probe, startup, 0, scope="onboarding", conversation=mission) as receive:
            expect(call(payload("POST", route, {"action": "start", "attempt_id": first_id})), 202)
            assert receive()["event"]["type"] == "turn_started"
            partial = receive()
            assert partial.get("event") == {"type": "text_delta", "delta": "fixture answer"}, partial

    hold.unlink()
    bound = fake.with_name("bound-codemode")
    bound.touch()
    (draft / "README.md").write_text("reviewed setup\n")
    fake.with_name("codemode.js").write_text("""
const page = await read({path: "README.md", format: "raw"});
if (page.content.trim() !== "reviewed setup") throw Error("read did not use the draft");
const anchored = await read({path: "README.md"});
if (!/^[0-9A-F]{4}$/.test(anchored.tag) || !anchored.anchored_content.includes("1:reviewed setup"))
    throw Error("expected an anchored draft read");
const listing = await ls({});
if (!listing.entries.some(entry => entry.name === "README.md")) throw Error("missing ls entry");
const found = await find({pattern: "README.md"});
if (!found.files.includes("README.md")) throw Error("missing find entry");
const hits = await grep({pattern: "reviewed setup", literal: true});
if (!hits.matches.some(hit => hit.path === "README.md")) throw Error("missing grep match");
let foreignRefused = false;
try { await read({path: "README.md", project: "00000000-0000-4000-8000-000000000099"}); }
catch (_) { foreignRefused = true; }
if (!foreignRefused) throw Error("foreign Project read was allowed");
const intent = {summary: 'Setup README', captain_handoff: 'Use the reviewed setup',
    workflow_skills: [[], [], [], []]};
const validation = await onboarding_ready({...intent, validate_only: true});
if (validation.status !== 'validated') throw Error(JSON.stringify(validation));
const first = await onboarding_ready(intent);
if (!first.ready || first.status !== 'staged') throw Error(JSON.stringify(first));
const repeated = await onboarding_ready(intent);
if (repeated.status !== 'already_staged') throw Error(JSON.stringify(repeated));
const web = await web_fetch({url: "https://example.test/report", max_chars: 256, timeout_ms: 8000});
if (!web.truncated || !web.overflow_id) throw Error(JSON.stringify(web));
return {review: first, web};
""")
    with iroh_host(probe, library, database, plan_env=env) as (call, startup):
        def post(action, **options):
            return call(payload("POST", route, {"action": action, **options}))

        with iroh_subscription(probe, startup, partial["seq"], scope="onboarding", conversation=mission) as receive:
            first_terminal = receive()
            assert first_terminal["turn_id"] == first_id
            assert first_terminal["event"] == {
                "type": "turn_finished", "status": "interrupted", "error": "host_interrupted",
            }
            expect(post("message", attempt_id=second_id, text="Discuss the setup"), 202)
            assert receive()["turn_id"] == second_id
            assert receive()["event"]["delta"] == "fixture answer"
            last = receive()
            assert last["event"]["status"] == "completed" and last["seq"] == 6
        expect(post("fixture_review"), 404)
        projected = expect(call(payload("GET", route)), 200)["session"]
        review = projected["proposal"]
        result = json.loads(fake.with_name("bound-result.json").read_text())
        assert result["review"]["status"] == "staged", result
        artifact = expect(call(payload("GET", f"/v1/codemode/artifacts/{result['web']['overflow_id']}")), 200)
        assert artifact["content"] == "\u03b1" * 300, artifact
        with sqlite3.connect(database) as db:
            owner = db.execute(
                "SELECT scope,conversation_id,turn_id FROM codemode_overflow_artifacts WHERE artifact_id=?",
                (result["web"]["overflow_id"],),
            ).fetchone()
        assert owner == ("onboarding", mission, second_id), owner
        assert review["paths"] == ["README.md"] and not review["confirmed"], review
        assert review["summary"] == "Setup README", review
        git_view = expect(call(payload("GET", f"{mission_path}/git")), 200)
        changes = git_view["projects"][0]["changes"]
        assert changes["staged"]["entries"] == [], git_view
        matches = [entry for entry in changes["unstaged"]["entries"] if entry["path"] == "README.md"]
        assert len(matches) == 1, git_view
        [readme] = matches
        assert "+reviewed setup" in readme["content"]["patch"], git_view
        activity = expect(call(payload("GET", f"/v1/chat-stream/onboarding/{mission}")), 200)
        assert activity["cursor"] == last["seq"]
        expect(post("complete", attempt=second_id), 409)
        expect(post("confirm", proposal_id="wrong"), 409)
        expect(post("confirm", proposal_id=review["id"]), 200)
        assert (checkout / "README.md").read_text() == original
        saved = expect(call(payload("GET", route)), 200)

    with iroh_host(probe, library, database, plan_env=env) as (call, startup):
        assert expect(call(payload("GET", route)), 200) == saved
        assert expect(call(payload("GET", f"/v1/codemode/artifacts/{result['web']['overflow_id']}")), 200) == artifact
        assert [turn["assistant"] for turn in saved["session"]["history"]] == ["fixture answer"] * 2
        with iroh_subscription(probe, startup, first_terminal["seq"], scope="onboarding", conversation=mission) as receive:
            assert [receive()["seq"] for _ in range(3)] == [4, 5, 6]
        with iroh_subscription(probe, startup, last["seq"] + 1, scope="onboarding", conversation=mission) as receive:
            resync = receive()
            assert (resync["scope"], resync["id"], resync["seq"]) == ("onboarding", mission, last["seq"])
            assert resync["event"]["type"] == "resync_required"
        stale = payload("POST", route, {"action": "complete", "attempt": first_id})
        assert expect(call(stale), 409) == {"code": "stale_attempt"}
        complete = payload("POST", route, {"action": "complete", "attempt": second_id})
        applied = expect(call(complete), 200)
        assert applied["status"] == "applied"
        replayed = expect(call(complete), 200)
        assert replayed["status"] == "already_applied"
        assert replayed["commit_oid"] == applied["commit_oid"]
        assert (checkout / "README.md").read_text() == "reviewed setup\n"
        assert git(home, "rev-parse", "HEAD", cwd=checkout) == applied["commit_oid"]
    # A blocked child never sends Finished. The Host must time it out and reap it.
    hung = database.parent / "hung-helper"
    pid_file = hung.with_suffix(".pid")
    bound.unlink()
    hung.write_text(
        f"#!{sys.executable}\n"
        "import os, sys, time\n"
        "from pathlib import Path\n"
        "sys.stdin.readline()\n"
        "Path(__file__).with_suffix('.pid').write_text(str(os.getpid()))\n"
        "time.sleep(30)\n"
    )
    hung.chmod(0o700)
    timeout_checkout = make_checkout(home, checkout.with_name("onboarding-timeout"), "timeout setup")
    timeout_env = {**env, "SAKTI_BLOOD_CODEMODE_HELPER": str(hung)}
    with iroh_host(probe, library, database, plan_env=timeout_env) as (call, startup):
        project = expect(call(payload("POST", PROJECTS, {"path": str(timeout_checkout)})), 201)
        setup = expect(call(payload("POST", f"/v1/projects/{project['project_id']}/onboarding", {
            "action": "prepare", "permission_mode": "ask_for_approval",
        })), 200)
        timeout_mission = setup["mission_id"]
        timeout_route = f"/v1/missions/{timeout_mission}/onboarding"
        with iroh_subscription(probe, startup, 0, scope="onboarding", conversation=timeout_mission) as receive:
            expect(call(payload("POST", timeout_route, {"action": "start", "attempt_id": first_id})), 202)
            assert receive()["event"]["type"] == "turn_started"
            assert receive()["event"]["type"] == "text_delta"
            assert receive()["event"] == {
                "type": "turn_finished", "status": "failed", "error": "codemode_failed",
            }
        assert not Path(f"/proc/{pid_file.read_text()}").exists(), "timed-out helper was not reaped"
        assert expect(call(payload("GET", timeout_route)), 200)["session"].get("proposal") is None
    print("Onboarding Iroh passed: bound ACP discovery, web overflow, review, restart, and completion")


def check_specify(probe, library, database, checkout, *, native_check=False):
    mission = "b1111111-1111-4111-8111-111111111111"
    request = "b2222222-2222-4222-8222-222222222222"
    provider = database.parent / "specify-acp"
    provider.write_text(f"#!{sys.executable}\n" + r'''
import json, sys
from pathlib import Path

def send(frame):
    print(json.dumps({"jsonrpc": "2.0", **frame}), flush=True)

for line in sys.stdin:
    msg = json.loads(line)
    if msg["method"] == "session/prompt":
        with Path(__file__).with_suffix(".prompts").open("a") as prompts:
            prompts.write("prompt\n")
        params = msg["params"]
        transport = params["_meta"]["saktiTools"]
        scope = {"sessionId": "specify-fixture", "binding": transport["binding"]}
        send({"method": transport["list"], "id": "discover", "params": scope})
        discovery = json.loads(sys.stdin.readline())
        assert discovery["id"] == "discover", discovery
        assert discovery["result"]["tools"][0]["name"] == "sakti_codemode"
        send({"method": transport["call"], "id": 42, "params": {
            **scope, "name": "sakti_codemode", "arguments": {
                "code": Path(__file__).with_suffix(".js").read_text(),
            },
        }})
        reply = json.loads(sys.stdin.readline())
        assert reply["id"] == 42 and not reply["result"]["isError"], reply
        assert json.loads(reply["result"]["content"][0]["text"]) == {"verified": True}, reply
        send({"method": "session/update", "params": {
            "sessionId": "specify-fixture", "update": {
                "sessionUpdate": "agent_message_chunk",
                "content": {"type": "text", "text": "Spec proposed"},
            },
        }})
    result = {
        "initialize": {"protocolVersion": 1},
        "_auth/status": {"authenticated": True, "configError": None},
        "session/new": {"sessionId": "specify-fixture"},
        "session/prompt": {"stopReason": "end_turn"},
    }[msg["method"]]
    send({"id": msg["id"], "result": result})
''')
    provider.chmod(0o700)
    env = {
        "SAKTI_BLOOD_PLAN_DB": str(database),
        "SAKTI_BLOOD_SPECIFY": "1",
        "SAKTI_BLOOD_DATA_DIR": str(database.parent),
        "SAKTI_BLOOD_VIBE_BIN": str(provider),
        "SAKTI_BLOOD_VIBE_CWD": str(database.parent),
        "SAKTI_BLOOD_CODEMODE_HELPER": str(library.with_name("sakti-psychoscript-helper")),
    }

    def payload(method, path, body=None):
        return json.dumps(envelope(method, path, body)).encode()

    def expect(reply, status):
        assert reply["status"] == status, reply
        return reply["body"]

    prefix = f"/v1/missions/{mission}"
    turn = payload("POST", f"{prefix}/turns", {"request_id": request, "text": "Write the spec"})
    spec = payload("GET", f"{prefix}/specification")
    activity = payload("GET", f"/v1/chat-stream/specify/{mission}")
    document = "# Specify\n\nImplement the reviewed change.\n"
    script = 'test "$(cat IMPLEMENTED.md)" = "Worker implemented the change."\n'
    script_write = ""
    check_field = ""
    if native_check:
        script_write = 'await workspace_write_text({project, path: "draft-check.sh", text: ' + json.dumps(script) + '});'
        check_field = ', verification_check: {script: "draft-check.sh", source: "mission_worktree"}'
    with iroh_host(probe, library, database, plan_env=env) as (call, startup):
        project = expect(call(payload("POST", PROJECTS, {"path": str(checkout)})), 201)
        project_id = project["project_id"]
        with sqlite3.connect(database) as db:
            db.execute("INSERT INTO mission_proposals(proposal_id,origin_id,current_revision) VALUES(?,?,1)", (mission, mission))
            db.execute("INSERT INTO mission_revisions VALUES(?,1,'{}','{}')", (mission,))
            db.execute(
                "INSERT INTO mission_approvals(mission_id,proposal_id,revision,conversation_id,brief_json,selection_json) VALUES(?,?,1,?,'{}','{}')",
                (mission, mission, "b3333333-3333-4333-8333-333333333333"),
            )
            pinned = project
            if native_check:
                base = git(checkout.parent / "home", "rev-parse", "HEAD", cwd=checkout)
                pinned = {**project, "base_branch": "refs/heads/main", "base_commit": base}
            db.execute("INSERT INTO mission_members VALUES(?,0,?,?)", (mission, project_id, json.dumps(pinned)))
        provider.with_suffix(".js").write_text(f"""
const project = {json.dumps(project_id)};
const markdown = {json.dumps(document)};
const found = await workspace_search_text({{project, query: "repository evidence"}});
if (!found.paths.includes("README.md")) throw Error("missing evidence");
const source = await workspace_read_text({{project, path: "README.md"}});
if (!source.text.includes("repository evidence")) throw Error("wrong evidence");
let refused = false;
try {{ await workspace_read_text({{project, path: "../README.md"}}); }}
catch (error) {{ refused = String(error).includes("invalid_path"); }}
if (!refused) throw Error("path was not refused");
let outside = false;
try {{
    await workspace_write_text({{project: "b4444444-4444-4444-8444-444444444444",
        path: "SPEC.md", text: markdown}});
}} catch (error) {{ outside = String(error).includes("unknown_project"); }}
if (!outside) throw Error("out-of-scope Project was not refused");
await workspace_write_text({{project, path: "SPEC.md", text: markdown}});
{script_write}
const proposal = await specify_propose({{markdown, projects: [project], deliverables: [{{
  id: "spec", title: "Specify the change", project_id: project, requires: [], reference_ids: []
}}]{check_field}}});
if (proposal.revision !== 1) throw Error("unexpected revision");
return {{verified: true}};
""")
        with delivery_activity(probe, startup, scope="specify", conversation=mission) as receive:
            expect(call(turn), 202)
            assert receive()["event"]["type"] == "turn_started"
            assert receive()["event"] == {"type": "text_delta", "delta": "Spec proposed"}
            terminal = receive()
            assert terminal["event"]["status"] == "completed", terminal
        expect(call(turn), 200)
        conflict = payload("POST", f"{prefix}/turns", {"request_id": request, "text": "Different prompt"})
        assert expect(call(conflict), 409) == {"code": "request_id_conflict"}
        review = expect(call(spec), 200)["current"]
        assert review["revision"] == 1 and review["proposal"]["markdown"] == document, review
        assert not review["confirmed"]
        assert expect(call(activity), 200)["cursor"] == terminal["seq"]
        draft = database.parent / "specify-worktrees" / mission
        assert (draft / "SPEC.md").read_text() == document
        assert not (checkout / "SPEC.md").exists()

    with iroh_host(probe, library, database, plan_env=env) as (call, startup):
        assert expect(call(spec), 200)["current"] == review
        expect(call(turn), 200)
        with delivery_activity(probe, startup, terminal["seq"] - 1, scope="specify", conversation=mission) as receive:
            assert receive() == terminal
        approval = f"{prefix}/specification/approval"
        expect(call(payload("POST", approval, {"revision": 2})), 409)
        confirm = payload("POST", approval, {"revision": 1})
        approved = expect(call(confirm), 200)
        assert approved["confirmed"] and expect(call(confirm), 200) == approved
        assert expect(call(spec), 200)["approved_revision"] == 1
        with sqlite3.connect(database) as db:
            assert db.execute(
                "SELECT count(*) FROM specify_operations WHERE mission_id=? AND kind='approve'", (mission,),
            ).fetchone() == (1,)
    if not native_check:
        with sqlite3.connect(database) as db:
            db.execute(
                "UPDATE specify_revisions SET content=json_set(content,'$.verification_check',json(?)) "
                "WHERE mission_id=? AND revision=1",
                (json.dumps({"script": "check-build.sh"}), mission),
            )
    print("Specify Iroh passed: ACP discovery, Psychoscript workspace edit, review and restart")
    build_provider = provider.with_name("build-acp")
    shutil.copy2(provider, build_provider)
    build_provider.with_suffix(".js").write_text(f"""
const project = {json.dumps(project_id)};
const source = await workspace_read_text({{project, path: "README.md"}});
if (!source.text.includes("repository evidence")) throw Error("wrong Build base");
await workspace_write_text({{project, path: "IMPLEMENTED.md", text: "Worker implemented the change.\\n"}});
await workspace_write_text({{project, path: "verify_sample.rs", text: "pub fn single_candidate_marker() {{}}\\n"}});
return {{verified: true}};
""")
    build = f"{prefix}/build"
    slices = payload("GET", f"{prefix}/work-slices")
    build_input = {
        "request_id": "b5555555-5555-4555-8555-555555555555",
        "revision": 1, "deliverable_id": "spec",
    }
    authorize = payload("POST", build, build_input)
    env.update(SAKTI_BLOOD_BUILD="1", SAKTI_BLOOD_VIBE_BIN=str(build_provider))
    with iroh_host(probe, library, database, plan_env=env) as (call, startup):
        expect(call(payload("POST", build, {**build_input, "revision": 2})), 409)
        if native_check:
            preview = expect(call(payload("GET", f"{prefix}/build-preview")), 200)
            assert preview["specification"]["content"]["verification_check"] == {
                "script": "draft-check.sh", "source": "mission_worktree",
            }
            draft_check = database.parent / "specify-worktrees" / mission / "draft-check.sh"
            draft_check.write_text("exit 11\n")
            refused = expect(call(authorize), 422)
            assert refused == {"code": "contract_freeze_check_snapshot_stale"}, refused
            draft_check.write_text(script)
        authorization = expect(call(authorize), 202)
        if native_check:
            with sqlite3.connect(database) as db:
                frozen = db.execute(
                    "SELECT b.verification_check_sha256, s.sha256, s.content FROM build_authorizations b "
                    "JOIN specify_verification_check_snapshots s USING(mission_id, revision) WHERE b.build_id=?",
                    (authorization["build_id"],),
                ).fetchone()
            assert frozen and frozen[0] == frozen[1] and frozen[2] == script.encode(), frozen
        build_id = authorization["build_id"]
        assert expect(call(payload("GET", build)), 200) == authorization
        # An early poll can precede durable materialization. Wait for the
        # stream to exist before subscribing from the beginning.
        deadline = time.monotonic() + 10
        while expect(call(slices), 200)["slice"] is None:
            assert time.monotonic() < deadline, "Build runner did not materialize a slice"
            time.sleep(0.05)
        with delivery_activity(probe, startup, scope="worker", conversation=build_id) as receive:
            started = receive()
            assert started["event"]["type"] == "turn_started", started
            finished = receive()
            while finished["event"]["type"] == "text_delta":
                finished = receive()
            assert finished["event"]["status"] == "completed", finished
            assert finished["turn_id"] == started["turn_id"]
        result = expect(call(slices), 200)
        assert result["slice"]["state"] == "awaiting_integration", result
        assert result["slice"]["attempt_id"] == finished["turn_id"]
        assert result["cursor"] == finished["seq"]
        assert result["diff"]["paths"] == ["IMPLEMENTED.md", "verify_sample.rs"], result
        assert "+Worker implemented the change." in result["diff"]["patch"], result
        assert not (checkout / "IMPLEMENTED.md").exists()

    with iroh_host(probe, library, database, plan_env=env) as (call, startup):
        assert expect(call(authorize), 200) == authorization
        assert expect(call(slices), 200) == result
        with delivery_activity(probe, startup, started["seq"], scope="worker", conversation=build_id) as receive:
            replayed = receive()
            while replayed["event"]["type"] == "text_delta":
                replayed = receive()
            assert replayed == finished, replayed
        assert build_provider.with_suffix(".prompts").read_text().splitlines() == ["prompt"]
    print("Build Iroh passed: approved Specify revision, real Worker diff, and restart replay")
    if native_check:
        draft_check.write_text("exit 17\n")

    reviewer = database.parent / "verify-acp"
    code_db_enabled = bool(os.environ.get("SAKTI_CODEDB_BIN"))
    reviewer.with_name("verify-project-id").write_text(project_id)
    if code_db_enabled:
        reviewer.with_name("verify-use-codedb").touch()
    reviewer.write_text(f"#!{sys.executable}\n" + r'''
import json, sys
from pathlib import Path

def send(frame):
    print(json.dumps({"jsonrpc": "2.0", **frame}), flush=True)

for line in sys.stdin:
    msg = json.loads(line)
    if msg["method"] == "session/prompt":
        params = msg["params"]
        transport = (params.get("_meta") or {}).get("saktiTools")
        prompt = json.dumps(params)
        assert "IMPLEMENTED.md" in prompt and "Implement the reviewed change." in prompt, params
        with Path(__file__).with_suffix(".prompts").open("a") as prompts:
            prompts.write(prompt + "\n")
        if Path(__file__).with_suffix(".hold").exists():
            continue
        assert transport, params
        project_file = Path(__file__).with_name("verify-project-id")
        project = project_file.read_text()
        code = (
            "const project = " + json.dumps(project) + ";"
            "const submit = () => tool_call({name:'verify.submit_verdict',arguments:{"
            "verdict:'passed',summary:'The patch satisfies the approved spec.'}});"
            "if ((await submit()).reason !== 'Inspect a pinned Project first') throw Error('missing evidence gate');"
            "const info = await tool_call({name:'verify.commit',arguments:{project}});"
            "const diff = await tool_call({name:'verify.diff',arguments:{path:'IMPLEMENTED.md'}});"
            "if (info.oid !== diff.head_commit || !diff.paths.includes('IMPLEMENTED.md')) throw Error('wrong candidate');"
            "if (!(await submit()).submitted) throw Error('verdict refused');"
            "if ((await submit()).reason !== 'Verdict already submitted') throw Error('duplicate verdict accepted');"
            "return true;"
        )
        send({"method": transport["call"], "id": 50, "params": {
            "sessionId": "verify-fixture", "binding": transport["binding"],
            "name": "sakti_codemode", "arguments": {"code": code},
        }})
        reply = json.loads(sys.stdin.readline())
        assert reply["id"] == 50 and not reply["result"]["isError"], reply
        if project_file.with_name("verify-use-codedb").exists():
            args = json.dumps({"project": project, "name": "single_candidate_marker"})
            send({"method": transport["call"], "id": 51, "params": {
                "sessionId": "verify-fixture", "binding": transport["binding"],
                "name": "sakti_codemode", "arguments": {
                    "code": "return await tool_call({name:'codedb.symbol', arguments:" + args + "});",
                },
            }})
            reply = json.loads(sys.stdin.readline())
            assert reply["id"] == 51 and not reply["result"]["isError"], reply
            text = json.loads(reply["result"]["content"][0]["text"])["text"]
            assert "single_candidate_marker" in text and "verify_sample.rs" in text, text
            Path(__file__).with_suffix(".codedb").touch()
        send({"method": "session/update", "params": {
            "sessionId": "verify-fixture", "update": {
                "sessionUpdate": "agent_message_chunk",
                "content": {"type": "text", "text": '{"verdict":"passed","summary":"The patch satisfies the approved spec."}'},
            },
        }})
    result = {
        "initialize": {"protocolVersion": 1},
        "_auth/status": {"authenticated": True, "configError": None},
        "session/new": {"sessionId": "verify-fixture"},
        "session/prompt": {"stopReason": "end_turn"},
    }[msg["method"]]
    send({"id": msg["id"], "result": result})
''')
    reviewer.chmod(0o700)
    env.update(SAKTI_BLOOD_VERIFY="1", SAKTI_BLOOD_VIBE_BIN=str(reviewer))
    verify_request = payload("GET", f"{prefix}/verify")
    diff_request = payload("GET", f"{prefix}/projects/{project_id}/diff")

    def verify_snapshot(name):
        return sqlite_snapshot(database, database.parent.with_name(name) / DB_FILE)

    interrupted_db = verify_snapshot("blood-verify-interrupted")
    failed_db = verify_snapshot("blood-verify-failed")
    with sqlite3.connect(failed_db) as db:
        if native_check:
            db.execute(
                "UPDATE build_authorizations SET verification_check_sha256=? WHERE build_id=?",
                ("0" * 64, build_id),
            )
        else:
            db.execute(
                "UPDATE build_authorizations SET specification=json_set(specification,'$.verification_check.script',?) "
                "WHERE build_id=?",
                ("check-fail.sh", build_id),
            )

    def wait_for_verify(call):
        deadline = time.monotonic() + 15
        while True:
            snapshot = expect(call(verify_request), 200)
            if snapshot and snapshot["phase"] not in ("integrating", "verifying"):
                return snapshot
            assert time.monotonic() < deadline, snapshot
            time.sleep(0.05)

    with iroh_host(probe, library, database, plan_env=env) as (call, _):
        verified = wait_for_verify(call)
        assert verified["phase"] == "in_review", verified
        assert verified["verdict_receipt"] == {
            "verdict": "passed", "summary": "The patch satisfies the approved spec.",
        }, verified
        assert verified["build_id"] == build_id and verified["revision"] == 1, verified
        assert verified["attempt_id"] == result["slice"]["attempt_id"], verified
        assert expect(call(slices), 200)["slice"]["state"] == "integrated"
        integrated = expect(call(diff_request), 200)
        commit = verified["mission_commit"]
        assert integrated == {**result["diff"], "mission_commit": commit,
                              "base_commit": authorization["base_commit"]}, integrated
        home = checkout.parent / "home"
        ref = f"refs/heads/sakti/blood-missions/{build_id}"
        assert git(home, "rev-parse", ref, cwd=checkout).strip() == commit
        assert git(home, "show", f"{commit}:IMPLEMENTED.md", cwd=checkout).strip() == "Worker implemented the change."
        assert git(home, "rev-parse", "HEAD", cwd=checkout).strip() == authorization["base_commit"]
        assert not (checkout / "IMPLEMENTED.md").exists()
        assert not (checkout / "verify_sample.rs").exists()
        assert reviewer.with_suffix(".codedb").exists() == code_db_enabled
    with iroh_host(probe, library, database, plan_env=env) as (call, _):
        assert expect(call(authorize), 200) == authorization
        assert expect(call(verify_request), 200) == verified
        assert expect(call(diff_request), 200) == integrated
    assert build_provider.with_suffix(".prompts").read_text().splitlines() == ["prompt"]
    prompts = reviewer.with_suffix(".prompts").read_text().splitlines()
    assert len(prompts) == 1 and commit in prompts[0], prompts

    holding_reviewer = reviewer.with_name("verify-hold-acp")
    shutil.copy2(reviewer, holding_reviewer)
    holding_reviewer.with_suffix(".hold").touch()
    interrupted_env = {
        **env, "SAKTI_BLOOD_PLAN_DB": str(interrupted_db),
        "SAKTI_BLOOD_VIBE_BIN": str(holding_reviewer),
    }
    with iroh_host(probe, library, interrupted_db, plan_env=interrupted_env, crash=True) as (call, _):
        deadline = time.monotonic() + 15
        while not holding_reviewer.with_suffix(".prompts").exists():
            assert time.monotonic() < deadline, expect(call(verify_request), 200)
            time.sleep(0.05)
        active = expect(call(verify_request), 200)
        assert active["phase"] == "verifying" and active["mission_commit"] == commit, active
    with iroh_host(probe, library, interrupted_db, plan_env=interrupted_env) as (call, _):
        interrupted = expect(call(verify_request), 200)
        assert interrupted["phase"] == "verify_blocked", interrupted
        assert "host_interrupted" in json.dumps(interrupted["verdict"]), interrupted
        assert interrupted["mission_commit"] == commit
        assert expect(call(diff_request), 200) == integrated

    failed_env = {**env, "SAKTI_BLOOD_PLAN_DB": str(failed_db)}
    with iroh_host(probe, library, failed_db, plan_env=failed_env) as (call, _):
        blocked = wait_for_verify(call)
        assert blocked["phase"] == "verify_blocked" and blocked["mission_commit"] == commit, blocked
        failure_code = "verification_check_unavailable" if native_check else "verification_check_failed"
        assert failure_code in json.dumps(blocked["verdict"]), blocked
    assert reviewer.with_suffix(".prompts").read_text().splitlines() == prompts
    print("Integrate and Verify Iroh passed: Mission commit, pinned check, read-only review, and restart")
    # The Merge lane reads the reviewed pin from the passing Verify snapshot.
    # Keep a backup of this state before the checkout or target tip moves.
    return {
        "database": database,
        "database_before_merge": sqlite_snapshot(
            database, database.parent.with_name("blood-merge-before") / DB_FILE
        ),
        "checkout": checkout,
        "home": checkout.parent / "home",
        "mission": mission,
        "project_id": project_id,
        "build_id": build_id,
        "base_commit": authorization["base_commit"],
        "mission_commit": commit,
        "env": env,
    }


def check_merge(probe, library, context):
    """First Merge: pinned fast-forward, replay, restart, and stale target."""
    database = context["database"]
    checkout = context["checkout"]
    home = context["home"]
    mission = context["mission"]
    mission_commit = context["mission_commit"]
    base_commit = context["base_commit"]
    prefix = f"/v1/missions/{mission}"
    merge_route = f"{prefix}/merge"
    verify_route = f"{prefix}/verify"
    request_id = "b6666666-6666-4666-8666-666666666666"
    other_review = "b7777777-7777-4777-8777-777777777777"
    moved_request = "b8888888-8888-4888-8888-888888888888"
    dirty_request = "b9999999-9999-4999-8999-999999999999"
    combined_request = "baaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"
    env = {**context["env"], "SAKTI_BLOOD_MERGE": "1"}

    def payload(method, path, body=None):
        return json.dumps(envelope(method, path, body)).encode()

    def expect(reply, status):
        assert reply["status"] == status, reply
        return reply["body"]

    def merge_state(call):
        """The latest Merge operation, or null before the first approval."""
        body = expect(call(payload("GET", merge_route)), 200)
        if body is None:
            return None
        assert isinstance(body, dict), body
        assert set(body) == {"request_id", "phase", "merged_commit", "error_code"}, body
        assert body["phase"] in ("queued", "done", "stale", "blocked"), body
        return body

    def wait_for_merge(call, expected_request):
        deadline = time.monotonic() + 20
        while True:
            state = merge_state(call)
            assert state is not None and state["request_id"] == expected_request, state
            if state["phase"] in ("done", "stale", "blocked"):
                return state
            assert state["phase"] == "queued", state
            assert time.monotonic() < deadline, state
            time.sleep(0.05)

    dirty_db = sqlite_snapshot(
        context["database_before_merge"], database.parent.with_name("blood-merge-dirty") / DB_FILE,
    )
    dirty_file = checkout / "local.txt"
    dirty_file.write_text("local edit\n")
    with iroh_host(probe, library, dirty_db, plan_env={**env, "SAKTI_BLOOD_PLAN_DB": str(dirty_db)}) as (call, _):
        reviewed = expect(call(payload("GET", verify_route)), 200)
        dirty_approve = payload("POST", merge_route, {
            "request_id": dirty_request, "review_id": reviewed["review_id"],
        })
        expect(call(dirty_approve), 202)
        dirty = wait_for_merge(call, dirty_request)
        assert dirty["phase"] == "blocked" and dirty["error_code"] == "dirty_target", dirty
        assert git(home, "rev-parse", "HEAD", cwd=checkout) == base_commit
        assert dirty_file.read_text() == "local edit\n"
    dirty_file.unlink()

    with iroh_host(probe, library, database, plan_env=env) as (call, _):
        verified = expect(call(payload("GET", verify_route)), 200)
        assert verified["phase"] == "in_review", verified
        assert verified["mission_commit"] == mission_commit, verified
        review_id = verified["review_id"]
        assert UUID_V4.match(review_id), review_id
        assert verified["target_branch"].split("/")[-1] == "main", verified
        assert verified["target_commit"] == base_commit, verified
        assert git(home, "rev-parse", "--abbrev-ref", "HEAD", cwd=checkout).strip() == "main"
        assert git(home, "rev-parse", "HEAD", cwd=checkout).strip() == base_commit
        assert merge_state(call) is None
        wrong_review = payload("POST", merge_route, {"request_id": request_id, "review_id": other_review})
        assert expect(call(wrong_review), 409) == {"code": "stale_state"}
        assert merge_state(call) is None
        approve = payload("POST", merge_route, {"request_id": request_id, "review_id": review_id})
        accepted = expect(call(approve), 202)
        assert accepted == {"request_id": request_id}, accepted
        # The persisted approval makes an exact replay idempotent. A changed
        # payload under the same request identity conflicts instead.
        assert expect(call(approve), 200) == accepted
        conflict = payload("POST", merge_route, {"request_id": request_id, "review_id": other_review})
        conflict_body = expect(call(conflict), 409)
        assert conflict_body == {"code": "idempotency_conflict"}, conflict_body
        done = wait_for_merge(call, request_id)
        assert done["phase"] == "done", done
        assert done["merged_commit"] == mission_commit, done
        assert done["error_code"] is None, done
        # The reviewed commit reached the real checkout as a fast-forward.
        assert git(home, "rev-parse", "HEAD", cwd=checkout).strip() == mission_commit
        assert git(home, "rev-parse", f"{mission_commit}^", cwd=checkout).strip() == base_commit
        assert git(home, "status", "--porcelain", cwd=checkout).strip() == ""
        assert (checkout / "IMPLEMENTED.md").read_text() == "Worker implemented the change.\n"
        assert git(home, "show", "HEAD:IMPLEMENTED.md", cwd=checkout).strip() == (
            "Worker implemented the change."
        )

    with iroh_host(probe, library, database, plan_env=env) as (call, _):
        final_review = expect(call(payload("GET", verify_route)), 200)
        assert final_review["review_id"] == review_id and final_review["phase"] == "done", final_review
        assert merge_state(call) == done
        assert expect(call(approve), 200) == accepted
        assert expect(call(conflict), 409) == conflict_body

    # Simulate stopping between Git's witness commit and the SQLite receipt.
    # Restore the persisted approval against the Git checkout it already moved.
    recovery_db = sqlite_snapshot(
        context["database_before_merge"], database.parent.with_name("blood-merge-recover") / DB_FILE,
    )
    with sqlite3.connect(recovery_db) as db:
        db.execute(
            "INSERT INTO blood_merge_operations("
            "request_id,build_id,review_id,project_id,target_branch,target_commit,mission_commit,phase"
            ") VALUES(?,?,?,?,?,?,?,'queued')",
            (request_id, context["build_id"], review_id, context["project_id"],
             verified["target_branch"], base_commit, mission_commit),
        )
    recovery_env = {**env, "SAKTI_BLOOD_PLAN_DB": str(recovery_db)}
    with iroh_host(probe, library, recovery_db, plan_env=recovery_env) as (call, _):
        assert wait_for_merge(call, request_id) == done
        assert expect(call(approve), 200) == accepted

    # A target tip that moved after the passing review invalidates the pin.
    # The backup keeps the before-move review while the disposable checkout
    # is rewound to the pinned tip and advanced to a new commit.
    moved_db = context["database_before_merge"]
    conflict_db = sqlite_snapshot(moved_db, database.parent.with_name("blood-merge-conflict") / DB_FILE)
    git(home, "reset", "-q", "--hard", base_commit, cwd=checkout)
    assert not (checkout / "IMPLEMENTED.md").exists()
    (checkout / "MOVED.md").write_text("target moved after review\n", encoding="utf-8")
    git(home, "add", "MOVED.md", cwd=checkout)
    git(home, "commit", "-q", "-m", "advance target after review", cwd=checkout)
    moved_tip = git(home, "rev-parse", "HEAD", cwd=checkout).strip()
    assert moved_tip not in (base_commit, mission_commit), moved_tip
    moved_env = {**env, "SAKTI_BLOOD_PLAN_DB": str(moved_db)}
    with iroh_host(probe, library, moved_db, plan_env=moved_env) as (call, _):
        moved_verify = expect(call(payload("GET", verify_route)), 200)
        assert moved_verify["phase"] == "in_review", moved_verify
        assert moved_verify["review_id"] == review_id, moved_verify
        assert moved_verify["target_commit"] == base_commit, moved_verify
        assert merge_state(call) is None
        stale_approve = payload(
            "POST", merge_route, {"request_id": moved_request, "review_id": review_id}
        )
        stale_ack = expect(call(stale_approve), 202)
        assert stale_ack == {"request_id": moved_request}, stale_ack
        stale = wait_for_merge(call, moved_request)
        assert stale["phase"] == "stale", stale
        assert stale["error_code"] == "review_pin_changed", stale
        assert stale["merged_commit"] is None, stale
        invalidated = expect(call(payload("GET", verify_route)), 200)
        assert invalidated["phase"] == "verify_blocked", invalidated
        # The moved target tip and its checkout contents are preserved.
        assert git(home, "rev-parse", "HEAD", cwd=checkout).strip() == moved_tip
        assert git(home, "status", "--porcelain", cwd=checkout).strip() == ""
        assert (checkout / "MOVED.md").read_text() == "target moved after review\n"
        assert not (checkout / "IMPLEMENTED.md").exists()
    with iroh_host(probe, library, moved_db, plan_env=moved_env) as (call, _):
        assert merge_state(call) == stale
        assert expect(call(stale_approve), 200) == stale_ack
        retry = payload("POST", f"{verify_route}/retry")
        expect(call(retry), 202)
        deadline = time.monotonic() + 15
        while True:
            combined = expect(call(payload("GET", verify_route)), 200)
            if combined["phase"] == "in_review":
                break
            assert time.monotonic() < deadline, combined
            time.sleep(0.05)
        combined_oid = combined["merge_candidate"]
        assert combined["target_commit"] == moved_tip and combined["mission_commit"] == mission_commit
        assert combined["review_id"] != review_id
        assert git(home, "show", "-s", "--format=%P", combined_oid, cwd=checkout) == f"{moved_tip} {mission_commit}"
        assert git(home, "rev-parse", "HEAD", cwd=checkout) == moved_tip
        assert expect(call(approve), 409)["code"] == "stale_state"
        combined_approve = payload("POST", merge_route, {
            "request_id": combined_request, "review_id": combined["review_id"],
        })
        combined_ack = expect(call(combined_approve), 202)
        landed = wait_for_merge(call, combined_request)
        assert landed["phase"] == "done" and landed["merged_commit"] == combined_oid, landed
        assert git(home, "rev-parse", "HEAD", cwd=checkout) == combined_oid
        assert (checkout / "MOVED.md").is_file() and (checkout / "IMPLEMENTED.md").is_file()
    with iroh_host(probe, library, moved_db, plan_env=moved_env) as (call, _):
        assert merge_state(call) == landed
        assert expect(call(combined_approve), 200) == combined_ack

    git(home, "reset", "-q", "--hard", base_commit, cwd=checkout)
    (checkout / "IMPLEMENTED.md").write_text("conflicting target edit\n")
    git(home, "add", "IMPLEMENTED.md", cwd=checkout)
    git(home, "commit", "-qm", "conflicting target edit", cwd=checkout)
    conflict_tip = git(home, "rev-parse", "HEAD", cwd=checkout)
    conflict_env = {**env, "SAKTI_BLOOD_PLAN_DB": str(conflict_db)}
    with iroh_host(probe, library, conflict_db, plan_env=conflict_env) as (call, _):
        expect(call(stale_approve), 202)
        assert wait_for_merge(call, moved_request)["phase"] == "stale"
        expect(call(retry), 202)
        deadline = time.monotonic() + 15
        while True:
            blocked = expect(call(payload("GET", verify_route)), 200)
            if "merge_conflict" in json.dumps(blocked["verdict"]):
                break
            assert time.monotonic() < deadline, blocked
            time.sleep(0.05)
        assert blocked["phase"] == "verify_blocked" and blocked["review_id"] is None
        assert expect(call(approve), 409)["code"] == "stale_state"
        assert git(home, "rev-parse", "HEAD", cwd=checkout) == conflict_tip
        assert (checkout / "IMPLEMENTED.md").read_text() == "conflicting target edit\n"
    print("Merge Iroh passed: fast-forward, combined review, conflict, and restart replay")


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
    onboarding_db = copy_store(empty_dir, root / "blood-onboarding") / DB_FILE
    onboarding_checkout = make_checkout(home, root / "onboarding-project", "original setup")
    check_onboarding(probe_binary, library, onboarding_db, onboarding_checkout, home)
    specify_db = copy_store(empty_dir, root / "blood-specify") / DB_FILE
    specify_checkout = make_checkout(home, root / "specify-project", "repository evidence")
    (specify_checkout / "check-build.sh").write_text(
        'test "$(cat IMPLEMENTED.md)" = "Worker implemented the change."\n'
    )
    (specify_checkout / "check-fail.sh").write_text("exit 7\n")
    git(home, "add", "check-build.sh", "check-fail.sh", cwd=specify_checkout)
    git(home, "commit", "-qm", "add pinned verification check", cwd=specify_checkout)
    merge_context = check_specify(probe_binary, library, specify_db, specify_checkout)
    check_merge(probe_binary, library, merge_context)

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
    args = sys.argv[1:]
    native_check = args[:1] == ["--native-check"]
    onboarding_only = args[:1] == ["--onboarding"]
    if native_check or onboarding_only:
        args = args[1:]
    if len(args) != 3:
        raise SystemExit(
            "usage: projects_parity.py [--native-check|--onboarding] HOST_BINARY PROBE_BINARY LIBHOST_BLOOD_SO"
        )
    host_binary, probe_binary, library = (Path(arg).resolve() for arg in args)
    for path in (host_binary, probe_binary, library, library.with_name("sakti-psychoscript-helper")):
        assert path.is_file(), f"missing {path}"
    root = Path(tempfile.mkdtemp(prefix="sakti-projects-parity-")).resolve()
    try:
        if onboarding_only:
            with RustHost(host_binary, root / "baseline"):
                pass
            database = copy_store(root / "baseline", root / "blood") / DB_FILE
            home = root / "home"
            home.mkdir()
            checkout = make_checkout(home, root / "project", "repository evidence")
            check_onboarding(probe_binary, library, database, checkout, home)
            return
        if native_check:
            with RustHost(host_binary, root / "baseline"):
                pass
            database = sqlite_snapshot(root / "baseline" / DB_FILE, root / "blood" / DB_FILE)
            home = root / "home"
            home.mkdir()
            checkout = make_checkout(home, root / "project", "repository evidence")
            check_specify(probe_binary, library, database, checkout, native_check=True)
            print("Native verification check passed: stale draft refused, frozen bytes executed after restart")
            return
        run(host_binary, probe_binary, library, root)
    finally:
        shutil.rmtree(root, ignore_errors=True)
    print("projects parity passed: Host HTTP equals Blood Iroh for every scenario")


if __name__ == "__main__":
    main()
