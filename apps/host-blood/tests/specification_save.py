"""Exercise revision-scoped Specification evidence over public Iroh."""

import json
import sqlite3
import sys
import uuid
from pathlib import Path
from tempfile import TemporaryDirectory

from projects_parity import DB_FILE, RustHost, copy_store, delivery_activity, envelope, git, iroh_host, make_checkout


def run(host, probe, library, root):
    with RustHost(host, root / "baseline"):
        pass
    database = copy_store(root / "baseline", root / "blood") / DB_FILE
    home = root / "home"
    home.mkdir()
    checkout = make_checkout(home, root / "checkout", "specification evidence")
    mission, conversation = str(uuid.uuid4()), str(uuid.uuid4())
    prefix = f"/v1/missions/{mission}/specification"
    provider = root / "capture-acp"
    provider.write_text(f"#!{sys.executable}\n" + r'''
import json
import sys
from pathlib import Path

def send(frame):
    print(json.dumps({"jsonrpc": "2.0", **frame}), flush=True)

for line in sys.stdin:
    message = json.loads(line)
    method = message["method"]
    if method == "session/prompt":
        binding = message["params"]["_meta"]["saktiTools"]
        send({"method": binding["call"], "id": 41, "params": {
            "sessionId": "specification-capture", "binding": binding["binding"],
            "name": "sakti_codemode", "arguments": {"code": Path(__file__).with_suffix(".js").read_text()},
        }})
        answer = json.loads(sys.stdin.readline())
        if "error" in answer or answer.get("result", {}).get("isError"):
            Path(__file__).with_suffix(".error").write_text(json.dumps(answer))
        assert answer["id"] == 41 and not answer["result"]["isError"], answer
    result = {
        "initialize": {"protocolVersion": 1},
        "_auth/status": {"authenticated": True, "configError": None},
        "session/new": {"sessionId": "specification-capture"},
        "session/prompt": {"stopReason": "end_turn"},
    }[method]
    send({"id": message["id"], "result": result})
''')
    provider.chmod(0o700)
    env = {"SAKTI_BLOOD_PLAN_DB": str(database), "SAKTI_BLOOD_SPECIFY": "1",
           "SAKTI_BLOOD_DATA_DIR": str(database.parent), "SAKTI_BLOOD_VIBE_BIN": str(provider),
           "SAKTI_BLOOD_VIBE_CWD": str(root),
           "SAKTI_BLOOD_CODEMODE_HELPER": str(library.with_name("sakti-psychoscript-helper"))}

    def send(call, method, path, status, body=None):
        reply = call(json.dumps(envelope(method, path, body)).encode())
        assert reply["status"] == status, (method, path, reply)
        return reply["body"]

    def preview(call, revision):
        return send(call, "GET", f"{prefix}/revisions/{revision}/references", 200)

    with iroh_host(probe, library, database, plan_env=env) as (call, _):
        project = send(call, "POST", "/v1/projects", 201, {"path": str(checkout)})
        project_id = project["project_id"]
        captured_script = "#!/bin/sh\nexit 0\n"
        provider.with_suffix(".js").write_text(f"""
const project = {json.dumps(project_id)};
await workspace_write_text({{project, path: 'checks.sh', text: {json.dumps(captured_script)}}});
return await specify_propose({{
    markdown: '# Leader check', projects: [project], deliverables: [{{
        id: 'implement', title: 'Implement the change', project_id: project,
        requires: [], reference_ids: []
    }}], verification_check: {{script: 'checks.sh', source: 'mission_worktree'}}
}});
""")
        # Establish a ready-to-Specify Mission. All revisions and capture run through Iroh.
        with sqlite3.connect(database) as db:
            db.execute("INSERT INTO mission_proposals(proposal_id,origin_id,current_revision) VALUES(?,?,1)", (mission, mission))
            db.execute("INSERT INTO mission_revisions VALUES(?,1,'{}','{}')", (mission,))
            db.execute("INSERT INTO mission_approvals(mission_id,proposal_id,revision,conversation_id,brief_json,selection_json) "
                       "VALUES(?,?,1,?,'{}','{}')", (mission, mission, conversation))
            pinned = {**project, "base_branch": "refs/heads/main",
                      "base_commit": git(home, "rev-parse", "HEAD", cwd=checkout)}
            db.execute("INSERT INTO mission_members VALUES(?,0,?,?)", (mission, project_id, json.dumps(pinned)))

        deliverable = {"id": "implement", "title": "Implement the change", "project_id": project_id,
                       "requires": [], "reference_ids": ["context"]}
        content = {"markdown": "# Initial revision\n", "projects": [{"project_id": project_id, "markdown": "Implement."}],
                   "deliverables": [deliverable]}
        evidence = {"id": "context", "purpose": "context", "source": {"kind": "mission", "name": "context.md"},
                    "audience_project_ids": [], "input": {"kind": "text", "text": "  Exact evidence.\n"}}
        captured = send(call, "PUT", f"{prefix}/referenced-revision", 201, {
            "request_id": str(uuid.uuid4()), "expected_revision": 0, "content": content, "references": [evidence],
        })
        first = preview(call, 1)
        assert first["references"] == captured["references"]
        assert first["references"][0]["text"] == evidence["input"]["text"]

        proposal = {"markdown": "# Revised Markdown\n", "projects": [project_id], "deliverables": [deliverable]}
        plain = {"request_id": str(uuid.uuid4()), "expected_revision": 1, "proposal": proposal}
        revised = send(call, "PUT", prefix, 200, plain)
        assert revised["revision"] == 2 and preview(call, 2) == first
        assert send(call, "PUT", prefix, 200, plain) == revised
        missing = {**plain, "request_id": str(uuid.uuid4()), "expected_revision": 2,
                   "proposal": {**proposal, "deliverables": [{**deliverable, "reference_ids": ["missing"]}]}}
        assert send(call, "PUT", prefix, 409, missing)["code"] == "deliverable_unknown_reference"
        send(call, "GET", f"{prefix}/revisions/3", 404)

        editor_content = {"markdown": "# Canonical editor save\n",
                          "projects": [{"project_id": project_id, "markdown": "Retain this appendix."}]}
        editor = {"request_id": str(uuid.uuid4()), "expected_revision": 2, "content": editor_content}
        canonical = send(call, "PUT", prefix, 201, editor)
        assert canonical["revision"] == 3
        assert canonical["content"]["projects"] == editor_content["projects"]
        assert canonical["content"]["deliverables"] == [deliverable]
        assert send(call, "PUT", prefix, 200, editor) == canonical
        assert preview(call, 3) == first
        retarget = {"request_id": str(uuid.uuid4()), "expected_revision": 3,
                    "content": {**editor_content, "verification_check": {
                        "script": "checks.sh", "source": "mission_worktree",
                    }}}
        refused = send(call, "PUT", prefix, 422, retarget)
        assert refused["code"] == "contract_freeze_check_snapshot_missing", refused
        send(call, "GET", f"{prefix}/revisions/4", 404)

        cleared = {**content, "deliverables": [{**deliverable, "reference_ids": []}]}
        send(call, "PUT", f"{prefix}/referenced-revision", 201, {
            "request_id": str(uuid.uuid4()), "expected_revision": 3, "content": cleared, "references": [],
        })
    with iroh_host(probe, library, database, plan_env=env) as (call, startup):
        assert preview(call, 1) == preview(call, 2) == preview(call, 3) == first
        assert preview(call, 4)["references"] == []
        with delivery_activity(probe, startup, scope="specify", conversation=mission) as receive:
            send(call, "POST", f"/v1/missions/{mission}/turns", 202,
                 {"request_id": str(uuid.uuid4()), "text": "Capture the verification check."})
            assert receive()["event"]["type"] == "turn_started"
            terminal = receive()["event"]
            assert terminal["type"] == "turn_finished" and terminal["status"] == "completed", terminal
        snapshot = preview(call, 5)["verification_check_snapshot"]
        assert snapshot["project_id"] == project_id and snapshot["path"] == "checks.sh", snapshot
        assert snapshot["text"] == captured_script and not (checkout / "checks.sh").exists()
    with iroh_host(probe, library, database, plan_env=env) as (call, _):
        assert preview(call, 5)["verification_check_snapshot"] == snapshot
    script = provider.with_suffix(".js")
    script.write_text("\n".join(line for line in script.read_text().splitlines()
                                if "workspace_write_text" not in line).replace("script: 'checks.sh'", "script: 'missing.sh'"))
    with iroh_host(probe, library, database, plan_env=env) as (call, startup):
        activity = send(call, "GET", f"/v1/chat-stream/specify/{mission}", 200)
        with delivery_activity(probe, startup, activity["cursor"], scope="specify", conversation=mission) as receive:
            send(call, "POST", f"/v1/missions/{mission}/turns", 202,
                 {"request_id": str(uuid.uuid4()), "text": "Reject a missing verification check."})
            assert receive()["event"]["type"] == "turn_started"
            rejected = receive()["event"]
            assert rejected == {"type": "turn_finished", "status": "failed",
                                "error": "contract_freeze_check_unavailable"}, (
                                    rejected, provider.with_suffix(".error").read_text()
                                    if provider.with_suffix(".error").exists() else None,
                                )
        send(call, "GET", f"{prefix}/revisions/6", 404)
        assert preview(call, 5)["verification_check_snapshot"] == snapshot
    print("Specification Iroh passed: editor replay, inherited evidence, explicit clearing, and Leader snapshot after restart")


if __name__ == "__main__":
    if len(sys.argv) != 4:
        raise SystemExit("usage: specification_save.py HOST_BINARY PROBE_BINARY LIBHOST_BLOOD_SO")
    with TemporaryDirectory(prefix="sakti-specification-save-") as directory:
        run(*(Path(value).resolve() for value in sys.argv[1:]), Path(directory))
