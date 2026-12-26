"""Exercise revision-scoped Specification evidence over public Iroh."""

import json
import sqlite3
import sys
import uuid
from pathlib import Path
from tempfile import TemporaryDirectory

from projects_parity import DB_FILE, RustHost, copy_store, envelope, iroh_host, make_checkout


def run(host, probe, library, root):
    with RustHost(host, root / "baseline"):
        pass
    database = copy_store(root / "baseline", root / "blood") / DB_FILE
    home = root / "home"
    home.mkdir()
    checkout = make_checkout(home, root / "checkout", "specification evidence")
    mission, conversation = str(uuid.uuid4()), str(uuid.uuid4())
    prefix = f"/v1/missions/{mission}/specification"
    provider = root / "unused-acp"
    provider.write_text(f"#!{sys.executable}\nraise SystemExit('Unexpected provider launch')\n")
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
        # Establish a ready-to-Specify Mission. All revisions and capture run through Iroh.
        with sqlite3.connect(database) as db:
            db.execute("INSERT INTO mission_proposals(proposal_id,origin_id,current_revision) VALUES(?,?,1)", (mission, mission))
            db.execute("INSERT INTO mission_revisions VALUES(?,1,'{}','{}')", (mission,))
            db.execute("INSERT INTO mission_approvals(mission_id,proposal_id,revision,conversation_id,brief_json,selection_json) "
                       "VALUES(?,?,1,?,'{}','{}')", (mission, mission, conversation))
            db.execute("INSERT INTO mission_members VALUES(?,0,?,?)", (mission, project_id, json.dumps(project)))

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

        cleared = {**content, "deliverables": [{**deliverable, "reference_ids": []}]}
        send(call, "PUT", f"{prefix}/referenced-revision", 201, {
            "request_id": str(uuid.uuid4()), "expected_revision": 2, "content": cleared, "references": [],
        })
    with iroh_host(probe, library, database, plan_env=env) as (call, _):
        assert preview(call, 1) == preview(call, 2) == first
        assert preview(call, 3)["references"] == []
    print("Specification Iroh passed: inherited evidence, exact replay, unknown reference refusal, and explicit clearing")


if __name__ == "__main__":
    if len(sys.argv) != 4:
        raise SystemExit("usage: specification_save.py HOST_BINARY PROBE_BINARY LIBHOST_BLOOD_SO")
    with TemporaryDirectory(prefix="sakti-specification-save-") as directory:
        run(*(Path(value).resolve() for value in sys.argv[1:]), Path(directory))
