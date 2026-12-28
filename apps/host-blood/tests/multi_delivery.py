"""Exercise the multi-Project Build through Merge through Iroh."""
import json
import sqlite3
import sys
import time
from pathlib import Path
from tempfile import TemporaryDirectory

from projects_parity import DB_FILE, RustHost, copy_store, envelope, git, iroh_host, iroh_subscription, make_checkout


def check_multi_delivery(probe, library, database, home):
    mission = "c1111111-1111-4111-8111-111111111111"
    request = "c2222222-2222-4222-8222-222222222222"
    conversation = "c3333333-3333-4333-8333-333333333333"
    first_merge = "c4444444-4444-4444-8444-444444444444"
    second_merge = "c5555555-5555-4555-8555-555555555555"
    unavailable_merge = "c6666666-6666-4666-8666-666666666666"
    workspace = database.parent
    api = make_checkout(home, workspace / "api", "api baseline")
    desktop = make_checkout(home, workspace / "desktop", "desktop baseline")
    for checkout in (api, desktop):
        (checkout / "check.sh").write_text('test -f RESULT.md\n')
        git(home, "add", "check.sh", cwd=checkout)
        git(home, "commit", "-qm", "add pinned check", cwd=checkout)
    api_base = git(home, "rev-parse", "HEAD", cwd=api)
    desktop_base = git(home, "rev-parse", "HEAD", cwd=desktop)
    # Worker writes and review replies are process-level ACP fixtures. The
    # first two prompts must overlap or the fixture refuses both.
    provider = workspace / "multi-acp"
    provider.write_text(f"#!{sys.executable}\n" + r'''
import json
import sys
import time
from pathlib import Path

root = Path(__file__).parent

def send(frame):
    print(json.dumps({"jsonrpc": "2.0", **frame}), flush=True)

for line in sys.stdin:
    msg = json.loads(line)
    if msg["method"] == "session/prompt":
        params = msg["params"]
        prompt = json.dumps(params)
        transport = (params.get("_meta") or {}).get("saktiTools")
        verifying = "Review the" in prompt or "verify.submit_verdict" in prompt or "ACCEPTANCE.md" in prompt and "desktop-slice" in prompt and "(" not in prompt.split("ACCEPTANCE.md")[0][-30:]
        deliverable = next((name for name in ("api-slice", "desktop-slice", "acceptance-slice")
                            if f"({name})" in prompt), None)
        if transport and deliverable is not None:
            projects = json.loads((root / "projects.json").read_text())
            if deliverable != "acceptance-slice":
                (root / deliverable).touch()
                deadline = time.monotonic() + 8
                while not ((root / "api-slice").exists() and (root / "desktop-slice").exists()):
                    assert time.monotonic() < deadline, "Workers did not overlap"
                    time.sleep(0.025)
            project = projects[1 if deliverable == "desktop-slice" else 0]
            args = json.dumps({"project": project, "path": "RESULT.md", "text": deliverable + "\n"})
            code = (
                'const prior = await workspace_read_text({project: ' + json.dumps(project)
                + ', path: "RESULT.md"}); if (!prior.text.includes("api-slice")) throw Error("wrong base");'
                if deliverable == "acceptance-slice" else ""
            )
            if deliverable == "acceptance-slice":
                args = json.dumps({"project": project, "path": "ACCEPTANCE.md", "text": "checked\n"})
            code += "await workspace_write_text(" + args + "); return {ok:true};"
            send({"method": transport["call"], "id": 42, "params": {
                "sessionId": "multi-fixture", "binding": transport["binding"],
                "name": "sakti_codemode", "arguments": {"code": code},
            }})
            reply = json.loads(sys.stdin.readline())
            assert reply["id"] == 42 and not reply["result"]["isError"], reply
        else:
            assert "ACCEPTANCE.md" in prompt and "desktop-slice" in prompt, params
            (root / "review-prompt").write_text(prompt)
            verdict = {"verdict": "passed", "summary": "Both Projects meet the specification."}
            if transport:
                projects = json.loads((root / "projects.json").read_text())
                code = (
                    "await tool_call({name:'verify.commit',arguments:{project:" + json.dumps(projects[0]) + "}});"
                    "return await tool_call({name:'verify.submit_verdict',arguments:" + json.dumps(verdict) + "});"
                )
                send({"method": transport["call"], "id": 80, "params": {
                    "sessionId": "multi-fixture", "binding": transport["binding"],
                    "name": "sakti_codemode", "arguments": {"code": code},
                }})
                reply = json.loads(sys.stdin.readline())
                assert reply["id"] == 80 and not reply["result"]["isError"], reply
            send({"method": "session/update", "params": {
                "sessionId": "multi-fixture", "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": {"type": "text", "text": json.dumps(verdict)},
                },
            }})
    result = {
        "initialize": {"protocolVersion": 1},
        "_auth/status": {"authenticated": True, "configError": None},
        "session/new": {"sessionId": "multi-fixture"},
        "session/prompt": {"stopReason": "end_turn"},
    }[msg["method"]]
    send({"id": msg["id"], "result": result})
''')
    provider.chmod(0o700)
    env = {
        "SAKTI_BLOOD_PLAN_DB": str(database),
        "SAKTI_BLOOD_BUILD": "1",
        "SAKTI_BLOOD_MULTI_PROJECT": "1",
        "SAKTI_BLOOD_DATA_DIR": str(workspace),
        "SAKTI_BLOOD_VIBE_BIN": str(provider),
        "SAKTI_BLOOD_VIBE_CWD": str(workspace),
        "SAKTI_BLOOD_CODEMODE_HELPER": str(library.with_name("sakti-psychoscript-helper")),
    }

    def request_json(call, method, suffix, body=None, status=200):
        path = suffix if suffix.startswith("/v1/") else f"/v1/missions/{mission}/{suffix}"
        reply = call(json.dumps(envelope(method, path, body)).encode())
        assert reply["status"] == status, (path, reply)
        return reply["body"]

    def wait_for(call, route, phases):
        deadline = time.monotonic() + 30
        while True:
            snapshot = request_json(call, "GET", route)
            if snapshot and snapshot["phase"] in phases:
                return snapshot
            if time.monotonic() >= deadline:
                raise AssertionError((route, snapshot, request_json(call, "GET", "work-slices")))
            time.sleep(0.05)

    # Seed the approved multi-Project revision using the real migrated schema.
    # Project JSON contains the public registered fields, with no saved Git pins.
    with iroh_host(probe, library, database, plan_env=env) as (call, startup):
        projects = [
            request_json(call, "POST", "/v1/projects", {"path": str(path)}, 201)
            for path in (api, desktop)
        ]
        ids = [project["project_id"] for project in projects]
        (workspace / "projects.json").write_text(json.dumps(ids))
        content = {
            "markdown": "# Multi-Project delivery",
            "projects": [{"project_id": value, "markdown": "Implement"} for value in ids],
            "deliverables": [
                {"id": "api-slice", "title": "API", "project_id": ids[0], "requires": [], "reference_ids": []},
                {"id": "desktop-slice", "title": "Desktop", "project_id": ids[1], "requires": [], "reference_ids": []},
                {"id": "acceptance-slice", "title": "Acceptance", "project_id": ids[0],
                 "requires": ["api-slice", "desktop-slice"], "reference_ids": []},
            ],
            "verification_check": {"script": "check.sh"},
        }
        with sqlite3.connect(database) as db:
            db.execute("INSERT INTO mission_proposals(proposal_id,origin_id,current_revision) VALUES(?,?,1)",
                       (mission, mission))
            db.execute("INSERT INTO mission_revisions VALUES(?,1,'{}','{}')", (mission,))
            db.execute(
                "INSERT INTO mission_approvals(mission_id,proposal_id,revision,conversation_id,brief_json,selection_json) "
                "VALUES(?,?,1,?,'{}','{}')", (mission, mission, conversation),
            )
            db.executemany("INSERT INTO mission_members VALUES(?,?,?,?)", [
                (mission, i, project["project_id"], json.dumps(project))
                for i, project in enumerate(projects)
            ])
            db.execute("INSERT INTO specify_revisions(mission_id,revision,origin,content) VALUES(?,1,'user',?)",
                       (mission, json.dumps(content)))
            db.execute("INSERT INTO mission_delivery_gate(mission_id,spec_revision,approved_revision) VALUES(?,1,1)",
                       (mission,))
        build_request = {"request_id": request, "revision": 1}
        graph = request_json(call, "POST", "build", build_request, 202)
        assert [project["base_commit"] for project in graph["projects"]] == [api_base, desktop_base]
        assert request_json(call, "POST", "build", build_request) == graph
        verified = wait_for(call, "verify", {"in_review", "verify_blocked", "changes_requested"})
        assert verified["phase"] == "in_review", verified
        review = verified["review"]
        assert [pin["project"]["project_id"] for pin in review["projects"]] == ids
        assert (workspace / "review-prompt").exists()
        slices = request_json(call, "GET", "work-slices")
        assert [item["slice"]["state"] for item in slices] == ["integrated"] * 3, slices
        assert slices[2]["base_commit"] == slices[0]["integrated_commit"]
        with iroh_subscription(probe, startup, 0, scope="worker", conversation=graph["build_id"]) as receive:
            events = [receive() for _ in range(6)]
        assert [event["seq"] for event in events] == list(range(1, 7)), events
        assert [event["event"]["type"] for event in events[:2]] == ["turn_started", "turn_started"], events
        assert events[4]["turn_id"] == slices[2]["slice"]["attempt_id"]
        assert events[5]["turn_id"] == events[4]["turn_id"]
        assert git(home, "rev-parse", "HEAD", cwd=api) == api_base
        assert git(home, "rev-parse", "HEAD", cwd=desktop) == desktop_base

        missing_checkout = desktop.with_name("desktop-unavailable")
        desktop.rename(missing_checkout)
        try:
            missing = {"request_id": unavailable_merge, "review_id": review["review_id"]}
            request_json(call, "POST", "merge", missing, 202)
            blocked = wait_for(call, "merge", {"blocked", "stale", "done"})
            assert blocked["phase"] == "blocked" and blocked["error_code"] == "checkout_unavailable", blocked
            assert blocked["blocked_project"] == ids[1] and not blocked["merged"], blocked
            assert git(home, "rev-parse", "HEAD", cwd=api) == api_base
        finally:
            missing_checkout.rename(desktop)

        dirty = desktop / "local.txt"
        dirty.write_text("local edit\n")
        first = {"request_id": first_merge, "review_id": review["review_id"]}
        request_json(call, "POST", "merge", first, 202)
        partial = wait_for(call, "merge", {"blocked", "stale", "done"})
        assert partial["phase"] == "blocked" and partial["blocked_project"] == ids[1], partial
        assert partial["error_code"] == "dirty_target", partial
        assert [p["project_id"] for p in partial["merged"]] == [ids[0]]
        api_result = git(home, "rev-parse", "HEAD", cwd=api)
        assert (api / "ACCEPTANCE.md").read_text() == "checked\n"
        assert dirty.read_text() == "local edit\n"
        assert git(home, "rev-parse", "HEAD", cwd=desktop) == desktop_base

    dirty.unlink()
    with iroh_host(probe, library, database, plan_env=env) as (call, startup):
        with iroh_subscription(probe, startup, events[4]["seq"], scope="worker", conversation=graph["build_id"]) as receive:
            assert receive() == events[5]
        assert request_json(call, "GET", "merge") == partial
        request_json(call, "POST", "merge", first)
        second = {"request_id": second_merge, "review_id": review["review_id"]}
        request_json(call, "POST", "merge", second, 202)
        done = wait_for(call, "merge", {"blocked", "stale", "done"})
        assert done["phase"] == "done" and [p["project_id"] for p in done["merged"]] == ids, done
        assert request_json(call, "GET", "verify")["phase"] == "done"
        assert git(home, "rev-parse", "HEAD", cwd=api) == api_result
        assert git(home, "for-each-ref", f"refs/sakti/mission-merge/{second_merge}", cwd=api) == ""
        assert (desktop / "RESULT.md").read_text() == "desktop-slice\n"
        assert request_json(call, "POST", "merge", second) == {"request_id": second_merge}
    print("Multi-Project Iroh passed: parallel Workers, DAG integration, combined Verify, partial Merge and restart")


def run_multi_delivery(host, probe, library, root):
    home = root / "multi-home"
    home.mkdir()
    baseline = root / "multi-baseline"
    with RustHost(host, baseline):
        pass
    database = copy_store(baseline, root / "blood-multi") / DB_FILE
    check_multi_delivery(probe, library, database, home)


if __name__ == "__main__":
    if len(sys.argv) != 4:
        raise SystemExit("usage: multi_delivery.py HOST_BINARY PROBE_BINARY LIBHOST_BLOOD_SO")
    host, probe, library = (Path(value).resolve() for value in sys.argv[1:])
    with TemporaryDirectory(prefix="sakti-multi-e2e-") as root:
        run_multi_delivery(host, probe, library, Path(root))
