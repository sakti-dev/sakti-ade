"""Verify pinned Plan evidence and durable cancellation over separate Iroh processes."""

import json
import os
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import time
import uuid

from plan_to_delivery import delivery_activity
from projects_parity import DB_FILE, RustHost, copy_store, envelope, git, iroh_host, make_checkout


def run(host, probe, library, root):
    baseline = root / "baseline"
    with RustHost(host, baseline):
        pass
    database = copy_store(baseline, root / "blood") / DB_FILE
    workspace = database.parent
    home = root / "home"
    home.mkdir()
    repositories = [
        make_checkout(home, workspace / name, content)
        for name, content in (("api", "original API"), ("desktop", "original desktop"))
    ]
    commits = {path.name: git(home, "rev-parse", "HEAD", cwd=path) for path in repositories}
    provider = workspace / "exploration-acp.py"
    provider.write_text(
        f"#!{sys.executable}\n" + r'''
import json
import os
from pathlib import Path
import sys
import time

root = Path(__file__).parent

def send(frame):
    print(json.dumps({"jsonrpc": "2.0", **frame}), flush=True)

def delta(text):
    send({"method": "session/update", "params": {
        "sessionId": "exploration", "update": {
            "sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text},
        },
    }})

for line in sys.stdin:
    message = json.loads(line)
    method = message["method"]
    if method == "session/prompt":
        params = message["params"]
        if "Hold this turn" in json.dumps(params):
            (root / "holding.pid").write_text(str(os.getpid()))
            delta("Retained partial findings")
            time.sleep(25)
        else:
            transport = params["_meta"]["saktiTools"]
            (root / "evidence-ready").touch()
            deadline = time.monotonic() + 12
            while not (root / "evidence-go").exists():
                assert time.monotonic() < deadline, "evidence gate timed out"
                time.sleep(0.02)
            ids = json.loads((root / "projects.json").read_text())
            first, second = [
                json.dumps({"project": project, "path": "README.md"}) for project in ids
            ]
            code = (
                "const a = await workspace_read_text(" + first + ");"
                "const b = await workspace_read_text(" + second + ");"
                "if (!a.text.includes('original API') || a.text.includes('new HEAD')) throw Error('unpinned API');"
                "if (!b.text.includes('original desktop')) throw Error('wrong Project');"
                "return {verified:true};"
            )
            send({"method": transport["call"], "id": 100, "params": {
                "sessionId": "exploration", "binding": transport["binding"],
                "name": "sakti_codemode", "arguments": {"code": code},
            }})
            reply = json.loads(sys.stdin.readline())
            assert reply["id"] == 100 and not reply["result"]["isError"], reply
            delta("Read both pinned Projects")
    result = {
        "initialize": {"protocolVersion": 1},
        "_auth/status": {"authenticated": True, "configError": None},
        "session/new": {"sessionId": "exploration"},
        "session/prompt": {"stopReason": "end_turn"},
    }[method]
    send({"id": message["id"], "result": result})
'''
    )
    provider.chmod(0o700)
    env = {
        "SAKTI_BLOOD_PLAN_DB": str(database),
        "SAKTI_BLOOD_VIBE_BIN": str(provider),
        "SAKTI_BLOOD_VIBE_CWD": str(workspace),
        "SAKTI_BLOOD_CODEMODE_HELPER": str(library.with_name("sakti-psychoscript-helper")),
    }

    def request(call, method, path, status, body=None):
        reply = call(json.dumps(envelope(method, path, body)).encode())
        assert reply["status"] == status, (method, path, reply)
        return reply["body"]

    def wait_for(check):
        deadline = time.monotonic() + 12
        while not check():
            assert time.monotonic() < deadline, "fixture did not reach its gate"
            time.sleep(0.03)

    with iroh_host(probe, library, database, plan_env=env) as (call, startup):
        projects = [request(call, "POST", "/v1/projects", 201, {"path": str(path)}) for path in repositories]
        ids = [project["project_id"] for project in projects]
        (workspace / "projects.json").write_text(json.dumps(ids))
        scope = dict(zip(ids, (commits[path.name] for path in repositories)))
        body = {"request_id": str(uuid.uuid4()), "text": "Read the pinned Projects", "project_ids": ids[::-1]}
        with delivery_activity(probe, startup) as receive:
            turn = request(call, "POST", "/v1/plan/turns", 202, body)
            assert receive()["event"]["type"] == "turn_started"
            wait_for((workspace / "evidence-ready").exists)
            path = f"/v1/explorations/{turn['exploration_id']}"
            current = request(call, "GET", path, 200)
            assert current["status"] == "running", current
            assert {project["project_id"]: project["commit"] for project in current["project_scope"]} == scope
            api = repositories[0]
            (api / "README.md").write_text("new HEAD\n")
            git(home, "add", "README.md", cwd=api)
            git(home, "commit", "-qm", "advance API", cwd=api)
            (workspace / "evidence-go").touch()
            assert receive()["event"] == {"type": "text_delta", "delta": "Read both pinned Projects"}
            terminal = receive()
            assert terminal["event"]["status"] == "completed", terminal
        completed = request(call, "GET", path, 200)
        assert completed["findings_text"] == "Read both pinned Projects", completed
        assert {project["project_id"]: project["commit"] for project in completed["project_scope"]} == scope

        hold = {"request_id": str(uuid.uuid4()), "text": "Hold this turn", "project_ids": ids}
        with delivery_activity(probe, startup, terminal["seq"]) as receive:
            held = request(call, "POST", "/v1/plan/turns", 202, hold)
            assert receive()["event"]["type"] == "turn_started"
            assert receive()["event"]["delta"] == "Retained partial findings"
            cancel = {"request_id": str(uuid.uuid4())}
            cancel_path = f"/v1/plan/turns/{hold['request_id']}/cancel"
            ack = request(call, "POST", cancel_path, 202, cancel)
            assert request(call, "POST", cancel_path, 200, cancel) == ack
            interrupted_event = receive()
            assert interrupted_event["event"]["status"] == "interrupted", interrupted_event
        interrupted_path = f"/v1/explorations/{held['exploration_id']}"
        interrupted = request(call, "GET", interrupted_path, 200)
        assert interrupted["status"] == "interrupted" and interrupted["findings_text"] == "Retained partial findings", interrupted
        pid = int((workspace / "holding.pid").read_text())

        def child_exited():
            try:
                os.kill(pid, 0)
                return False
            except ProcessLookupError:
                return True

        wait_for(child_exited)
        request(call, "GET", "/v1/explorations/invalid", 400)
        request(call, "GET", f"/v1/explorations/{uuid.uuid4()}", 404)

    with iroh_host(probe, library, database, plan_env=env) as (call, startup):
        assert request(call, "GET", path, 200) == completed
        assert request(call, "GET", interrupted_path, 200) == interrupted
        assert request(call, "POST", "/v1/plan/turns", 200, body)["exploration_id"] == turn["exploration_id"]
        with delivery_activity(probe, startup, interrupted_event["seq"] - 1) as receive:
            assert receive() == interrupted_event
    print("Plan Exploration Iroh passed: pinned evidence after HEAD moved, cancellation, retained findings, replay and restart")


if __name__ == "__main__":
    if len(sys.argv) != 4:
        raise SystemExit("usage: plan_exploration.py HOST_BINARY PROBE_BINARY LIBHOST_BLOOD_SO")
    binaries = (Path(value).resolve() for value in sys.argv[1:])
    with TemporaryDirectory(prefix="sakti-plan-exploration-") as directory:
        run(*binaries, Path(directory))
