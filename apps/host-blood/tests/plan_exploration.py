"""Verify pinned Plan evidence and durable cancellation over separate Iroh processes."""

import json
import os
from pathlib import Path
import sqlite3
import sys
from tempfile import TemporaryDirectory
import time
import uuid

from plan_to_delivery import delivery_activity, write_fixture_web_helper
from projects_parity import DB_FILE, RustHost, copy_store, envelope, git, iroh_host, make_checkout


def run(host, probe, library, root):
    baseline = root / "baseline"
    with RustHost(host, baseline):
        pass
    database = copy_store(baseline, root / "blood") / DB_FILE
    workspace = database.parent
    legacy_id = str(uuid.uuid4())
    legacy = workspace / "skills" / legacy_id
    legacy.mkdir(parents=True)
    (legacy / "SKILL.md").write_text(
        "---\nname: legacy-skill\ndescription: Adopted from Rust.\n---\nLegacy body.\n"
    )
    with sqlite3.connect(database) as db:
        db.execute(
            "INSERT INTO managed_skills (id, source, slug, name, enabled) VALUES (?, ?, ?, ?, 1)",
            (legacy_id, "fixture/legacy", "legacy-skill", "legacy-skill"),
        )
    catalog_root = workspace / "catalog"
    catalog = catalog_root / "skills" / "fixture-skill"
    (catalog / "references").mkdir(parents=True)
    (catalog / "SKILL.md").write_text(
        "---\nname: fixture-skill\ndescription: Installed fixture.\n---\nFixture body.\n"
    )
    notes = catalog / "references" / "notes.md"
    notes.write_text("Pinned supporting file.\n")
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
import traceback

root = Path(__file__).parent

def report_error(error_type, error, trace):
    with (root / "provider-error.log").open("a") as log:
        traceback.print_exception(error_type, error, trace, file=log)

sys.excepthook = report_error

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
        if "Return the General fixture summary" in json.dumps(params):
            delta("General child finished")
        elif "Return the Explore fixture summary" in json.dumps(params):
            background = "background" in params["prompt"][0]["text"]
            if background:
                (root / "background-ready").touch()
                until = time.monotonic() + 20
                while not (root / "background-go").exists():
                    assert time.monotonic() < until
                    time.sleep(0.03)
            transport = params["_meta"]["saktiTools"]
            local, foreign = json.loads((root / "projects.json").read_text())
            code = (
                "const page=await read({path:'README.md',project:" + json.dumps(local) + "});"
                "if (!page.content.includes('original API') || page.content.includes('new HEAD'))"
                "throw Error('Explore lost its Project pin');"
                "let denied=false;"
                "try { await read({path:'README.md',project:" + json.dumps(foreign) + "}); }"
                "catch (_) { denied=true; }"
                "if (!denied) throw Error('Explore read a foreign Project');"
                "return await web_fetch({url:'https://example.test/report',"
                "format:'markdown',max_chars:256,timeout_ms:8000});"
            )
            send({"method": transport["call"], "id": 200, "params": {
                "sessionId": "exploration", "binding": transport["binding"],
                "name": "sakti_codemode", "arguments": {"code": code},
            }})
            reply = json.loads(sys.stdin.readline())
            assert reply["id"] == 200 and not reply["result"]["isError"], reply
            web = json.loads(reply["result"]["content"][0]["text"])
            assert web["content"] == "\u03b1" * 256 and web["truncated"], web
            assert web["final_url"] == "https://example.test/summary", web
            suffix = "background" if background else "foreground"
            (root / f"explore-web-{suffix}").write_text(web["overflow_id"])
            delta("Explore child finished")
        elif "Hold this turn" in json.dumps(params):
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
                "const legacy = await read_skill({name:'legacy-skill'});"
                "const skill = await read_skill({name:'fixture-skill'});"
                "const notes = await read_skill({name:'fixture-skill',path:'references/notes.md'});"
                "if (!legacy.content.includes('Legacy body.')) throw Error('legacy skill missing');"
                "if (!skill.content.includes('Fixture body.')) throw Error('installed skill missing');"
                "if (!notes.content.includes('Pinned supporting file.')) throw Error('supporting file changed');"
                "const missions = await mission_list({});"
                "if (!Array.isArray(missions.missions) || missions.missions.length !== 0)"
                "throw Error('unexpected Mission inventory');"
                "const workers = await worker_list({});"
                "if (!Array.isArray(workers.workers) || workers.workers.length !== 0)"
                "throw Error('unexpected Worker inventory');"
                "return await web_fetch({url:'https://example.test/report',"
                "format:'markdown',max_chars:256,timeout_ms:8000});"
            )
            send({"method": transport["call"], "id": 100, "params": {
                "sessionId": "exploration", "binding": transport["binding"],
                "name": "sakti_codemode", "arguments": {"code": code},
            }})
            reply = json.loads(sys.stdin.readline())
            assert reply["id"] == 100 and not reply["result"]["isError"], reply
            web = json.loads(reply["result"]["content"][0]["text"])
            assert web["content"] == "\u03b1" * 256 and web["truncated"], web
            (root / "captain-web").write_text(web["overflow_id"])
            children = (
                ("general", "General", {}),
                ("explore", "Explore", {"projects": [ids[0]]}),
            )
            for request_id, (preset, title, scope) in enumerate(children, 101):
                args = {"preset": preset, "task": f"Return the {title} fixture summary", **scope}
                child_code = (
                    "const found = await tool_search({query:'subagent.run'});"
                    "const doc = found.tools.find(tool => tool.name === 'subagent.run');"
                    "if (!doc?.summary.includes('bounded read-only task') || "
                    "doc.inputSchema.properties.preset.type !== 'string') "
                    "throw Error('missing Captain subagent declaration');"
                    "return await tool_call({name:'subagent.run',arguments:" + json.dumps(args) + "});"
                )
                send({"method": transport["call"], "id": request_id, "params": {
                    "sessionId": "exploration", "binding": transport["binding"],
                    "name": "sakti_codemode", "arguments": {"code": child_code},
                }})
                reply = json.loads(sys.stdin.readline())
                assert reply["id"] == request_id and not reply["result"]["isError"], reply
                result = json.loads(reply["result"]["content"][0]["text"])
                assert result["child_run_id"] and f"{title} child finished" in result["summary"], result
                (root / f"{preset}-child-id").write_text(result["child_run_id"])
            args = {"preset": "explore", "task": "Return the Explore fixture summary in background",
                    "projects": [ids[0]], "background": True}
            launch = "await subagent_run(" + json.dumps(args) + ")"
            send({"method": transport["call"], "id": 103, "params": {
                "sessionId": "exploration", "binding": transport["binding"], "name": "sakti_codemode",
                "arguments": {"code": "return [" + launch + "," + launch + "];"},
            }})
            reply = json.loads(sys.stdin.readline())
            assert reply["id"] == 103 and not reply["result"]["isError"], reply
            first, second = json.loads(reply["result"]["content"][0]["text"])
            assert first == second and first["status"] == "running" and first["background"], (first, second)
            (root / "background-child-id").write_text(first["child_run_id"])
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
        "SAKTI_BLOOD_DATA_DIR": str(workspace),
        "SAKTI_BLOOD_SKILL_CATALOG_FIXTURE": str(catalog_root),
        "SAKTI_BLOOD_VIBE_BIN": str(provider),
        "SAKTI_BLOOD_VIBE_CWD": str(workspace),
        "SAKTI_BLOOD_CODEMODE_HELPER": str(library.with_name("sakti-psychoscript-helper")),
        "SAKTI_BLOOD_WEB_FETCH_HELPER": write_fixture_web_helper(workspace),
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
        skill_route = "/v1/skills/managed"
        published = request(call, "GET", skill_route, 200)["skills"]
        assert any(row["skill_id"] == legacy_id and row["enabled"] for row in published), published
        installation = {
            "request_id": str(uuid.uuid4()), "source": "fixture/catalog",
            "slug": "fixture-skill", "expected_revision": 0,
        }
        installed = request(call, "POST", f"{skill_route}/install", 201, installation)
        assert request(call, "POST", f"{skill_route}/install", 200, installation) == installed
        skill_id = installed["skill_id"]
        request(call, "PUT", f"{skill_route}/{skill_id}", 200, {
            "request_id": str(uuid.uuid4()), "skill_id": skill_id,
            "expected_revision": 1, "enabled": True,
        })
        notes.write_text("Changed source file.\n")
        projects = [request(call, "POST", "/v1/projects", 201, {"path": str(path)}) for path in repositories]
        ids = [project["project_id"] for project in projects]
        # Set up an approved workflow, then roll the catalog head forward.
        # The provider's ordinary read_skill call must still use revision 1.
        with sqlite3.connect(database) as db:
            db.executemany(
                "INSERT INTO blood_project_workflow_approvals(project_id, approval_key) VALUES (?, ?)",
                [(project_id, "plan-exploration-fixture") for project_id in ids],
            )
            db.executemany(
                "INSERT INTO blood_project_workflow_items "
                "(project_id, role, position, skill_id, revision, name) VALUES (?, 'plan', 0, ?, 1, ?)",
                [(project_id, skill_id, installed["name"]) for project_id in ids],
            )
        revision_two = request(call, "POST", skill_route, 200, {
            "request_id": str(uuid.uuid4()), "skill_id": skill_id, "expected_revision": 1,
            "name": installed["name"], "description": installed["description"],
            "markdown": "New catalog instructions.", "roles": installed["roles"],
            "project_ids": installed["project_ids"],
        })
        assert revision_two["revision"] == 2, revision_two
        with sqlite3.connect(database) as db:
            db.execute(
                "INSERT INTO blood_skill_files(skill_id, revision, path, content) VALUES (?, 2, ?, ?)",
                (skill_id, "references/notes.md", "New catalog supporting file.\n"),
            )
        (workspace / "projects.json").write_text(json.dumps(ids))
        scope = dict(zip(ids, (commits[path.name] for path in repositories)))
        body = {"request_id": str(uuid.uuid4()), "text": "Read the pinned Projects", "project_ids": ids[::-1]}
        with delivery_activity(probe, startup, timeout=35) as receive:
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
            event = receive()["event"]
            diagnostic = workspace / "provider-error.log"
            assert event == {"type": "text_delta", "delta": "Read both pinned Projects"}, (
                event, diagnostic.read_text() if diagnostic.exists() else "",
            )
            terminal = receive()
            assert terminal["event"]["status"] == "completed", terminal
        completed = request(call, "GET", path, 200)
        assert completed["findings_text"] == "Read both pinned Projects", completed
        assert {project["project_id"]: project["commit"] for project in completed["project_scope"]} == scope
        captain_artifact = (workspace / "captain-web").read_text()
        artifact = request(call, "GET", f"/v1/codemode/artifacts/{captain_artifact}", 200)
        assert artifact["content"] == "\u03b1" * 300 and artifact["total_bytes"] == 600, artifact
        with sqlite3.connect(database) as db:
            row = db.execute(
                "SELECT scope,conversation_id,turn_id,script_id FROM codemode_overflow_artifacts "
                "WHERE artifact_id=?", (captain_artifact,),
            ).fetchone()
        assert row and row[:3] == ("plan", "captain", turn["request_id"]) and row[3], row
        wait_for((workspace / "background-ready").exists)
        background_id = (workspace / "background-child-id").read_text()

        def background_receipt():
            with sqlite3.connect(database) as db:
                return db.execute(
                    "SELECT r.status, a.current_attempt FROM subagent_runs r "
                    "JOIN subagent_assignments a ON a.child_id=r.id WHERE r.id=?", (background_id,),
                ).fetchone()

        status, attempt = background_receipt()
        assert status == "running"
        (workspace / "background-go").touch()
        wait_for(lambda: background_receipt()[0] == "completed")
        assert background_receipt() == ("completed", attempt)
        for lane in ("foreground", "background"):
            artifact_id = (workspace / f"explore-web-{lane}").read_text()
            artifact = request(call, "GET", f"/v1/codemode/artifacts/{artifact_id}", 200)
            assert artifact["content"] == "\u03b1" * 300 and artifact["total_bytes"] == 600, artifact
            owner = background_id if lane == "background" else (workspace / "explore-child-id").read_text()
            with sqlite3.connect(database) as db:
                row = db.execute(
                    "SELECT o.scope,o.conversation_id,o.turn_id,o.script_id,a.current_attempt "
                    "FROM codemode_overflow_artifacts o JOIN subagent_assignments a "
                    "ON a.child_id=o.conversation_id WHERE o.artifact_id=?", (artifact_id,),
                ).fetchone()
            assert row and row[:2] == ("subagent", owner) and row[2] == row[4] and row[3], row

        hold = {"request_id": str(uuid.uuid4()), "text": "Hold this turn", "project_ids": ids}
        with delivery_activity(probe, startup, terminal["seq"]) as healthy:
            held = request(call, "POST", "/v1/plan/turns", 202, hold)
            started = healthy()
            assert started["event"]["type"] == "turn_started"
            with delivery_activity(probe, startup, terminal["seq"]) as disconnected:
                assert disconnected() == started
            with delivery_activity(probe, startup, started["seq"]) as resumed:
                partial = healthy()
                assert partial["event"]["delta"] == "Retained partial findings"
                assert resumed() == partial
                cancel = {"request_id": str(uuid.uuid4())}
                cancel_path = f"/v1/plan/turns/{hold['request_id']}/cancel"
                ack = request(call, "POST", cancel_path, 202, cancel)
                assert request(call, "POST", cancel_path, 200, cancel) == ack
                interrupted_event = healthy()
                assert interrupted_event["event"]["status"] == "interrupted", interrupted_event
                assert resumed() == interrupted_event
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

    abandoned_child_id = str(uuid.uuid4())
    with sqlite3.connect(database) as db:
        db.execute(
            "INSERT INTO subagent_runs(id,parent_scope,parent_id,preset,arguments,title,task,status,started_ms)"
            " VALUES (?,'plan',?,'general','{}','Abandoned child','Fixture task','running',1)",
            (abandoned_child_id, hold["request_id"]),
        )

    with iroh_host(probe, library, database, plan_env=env) as (call, startup):
        persisted = request(call, "GET", skill_route, 200)["skills"]
        for stable_id, revision in ((legacy_id, 1), (skill_id, 2)):
            matches = [row for row in persisted if row["skill_id"] == stable_id]
            assert len(matches) == 1 and matches[0]["revision"] == revision and matches[0]["enabled"], persisted
        assert request(call, "GET", path, 200) == completed
        assert request(call, "GET", interrupted_path, 200) == interrupted
        assert request(call, "POST", "/v1/plan/turns", 200, body)["exploration_id"] == turn["exploration_id"]
        with delivery_activity(probe, startup, interrupted_event["seq"] - 1) as receive:
            assert receive() == interrupted_event
        children = {preset: (workspace / f"{preset}-child-id").read_text() for preset in ("general", "explore")}
        with sqlite3.connect(f"{database.as_uri()}?mode=ro", uri=True) as db:
            rows = db.execute(
                "SELECT preset, id, status FROM subagent_runs WHERE parent_scope='plan' AND parent_id=?",
                (turn["request_id"],),
            ).fetchall()
            recovered = db.execute(
                "SELECT status, ended_ms FROM subagent_runs WHERE id=?", (abandoned_child_id,),
            ).fetchone()
        expected = [(preset, child_id, "completed") for preset, child_id in children.items()]
        expected.append(("explore", background_id, "completed"))
        assert sorted(rows) == sorted(expected), rows
        assert background_receipt() == ("completed", attempt)
        assert recovered and recovered[0] == "interrupted" and recovered[1] >= 1, recovered
    print(
        "Plan Exploration Iroh passed: scoped inventory, foreground and background children, "
        "pinned reads, restart recovery, skills, reconnect and cancellation"
    )


if __name__ == "__main__":
    if len(sys.argv) != 4:
        raise SystemExit("usage: plan_exploration.py HOST_BINARY PROBE_BINARY LIBHOST_BLOOD_SO")
    binaries = (Path(value).resolve() for value in sys.argv[1:])
    with TemporaryDirectory(prefix="sakti-plan-exploration-") as directory:
        run(*binaries, Path(directory))
