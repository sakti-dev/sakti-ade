"""Drive reviewed Mission approval and Leader retry through Iroh and fake ACP."""

import json
import sys
import time
from pathlib import Path
from tempfile import TemporaryDirectory
from uuid import uuid4

from mission_commands import send
from projects_parity import DB_FILE, RustHost, envelope, iroh_host, make_checkout, sqlite_snapshot


def run(host, probe, library, root):
    with RustHost(host, root / "rust"):
        pass
    store = root / "blood"
    database = sqlite_snapshot(root / "rust" / DB_FILE, store / DB_FILE)
    home = root / "home"
    home.mkdir()
    checkout = make_checkout(home, store / "project", "Mission evidence")
    provider = store / "fixture-acp"
    provider.write_text(f"#!{sys.executable}\n" + r'''
import json
from pathlib import Path
import sys

root = Path(__file__).parent
session = "mission-leader-fixture"

def send(message):
    print(json.dumps({"jsonrpc": "2.0", **message}), flush=True)

for line in sys.stdin:
    request = json.loads(line)
    method = request["method"]
    if method == "session/prompt":
        leader = "Draft the Specification" in json.dumps(request["params"])
        if leader:
            with (root / "leader-prompts").open("a") as log:
                log.write("kickoff\n")
            if not (root / "allow-retry").exists():
                sys.exit(1)
        send({"method": "session/update", "params": {
            "sessionId": session, "update": {"sessionUpdate": "agent_message_chunk",
                "content": {"type": "text", "text": "Leader reply" if leader else "Plan reply"}},
        }})
    result = {
        "initialize": {"protocolVersion": 1},
        "_auth/status": {"authenticated": True, "configError": None},
        "session/new": {"sessionId": session},
        "session/prompt": {"stopReason": "end_turn"},
    }[method]
    send({"id": request["id"], "result": result})
''')
    provider.chmod(0o700)
    env = {
        "SAKTI_BLOOD_PLAN_DB": str(database),
        "SAKTI_BLOOD_SPECIFY": "1",
        "SAKTI_BLOOD_DATA_DIR": str(store),
        "SAKTI_BLOOD_VIBE_BIN": str(provider),
        "SAKTI_BLOOD_VIBE_CWD": str(store),
        "SAKTI_BLOOD_CODEMODE_HELPER": str(library.with_name("sakti-psychoscript-helper")),
    }

    def wait_for(read, ready):
        deadline = time.monotonic() + 20
        while True:
            value = read()
            if ready(value):
                return value
            assert time.monotonic() < deadline, value
            time.sleep(0.05)

    with iroh_host(probe, library, database, plan_env=env) as (call, _):
        project = send(call, "POST", "/v1/projects", {"path": str(checkout)}, 201)["project_id"]
        origin = str(uuid4())
        send(call, "POST", "/v1/plan/turns", {
            "request_id": origin, "text": "Plan the change", "project_ids": [project],
        }, 202)
        wait_for(lambda: send(call, "GET", "/v1/plan", None, 200)["turns"],
                 lambda turns: any(row["request_id"] == origin and row["status"] == "completed" for row in turns))
        brief = {"title": "Leader kickoff", "objective": "Draft the Specification",
                 "constraints": [], "acceptance_criteria": ["Keep evidence"], "exploration_ids": []}
        selection = {"configuration": {"agent_id": "vibe", "model": None, "options": {}}, "profile_id": None}
        proposal = send(call, "POST", "/v1/mission-proposals", {
            "request_id": str(uuid4()), "origin_request_id": origin,
            "input": {"brief": brief, "projects": [{"project_id": project, "base_branch": "refs/heads/main"}],
                      "leader_selection": selection},
        }, 201)
        approval_path = f"/v1/mission-proposals/{proposal['proposal_id']}/approval"
        approval = {"revision": proposal["revision"], "leader_selection": selection, "permission_mode": "ask_for_approval"}
        approved = send(call, "POST", approval_path, approval, 201)
        assert approved["proposal"]["brief"] == brief, approved
        mission = approved["mission"]
        initial = mission["leader_attempt"]["attempt_id"]
        mission_path = f"/v1/missions/{mission['mission_id']}"

        def attempt():
            reply = call(json.dumps(envelope("GET", mission_path)).encode())
            if reply == {"status": 503, "body": {"code": "store_unavailable"}}:
                return {"status": "store_unavailable"}
            assert reply["status"] == 200, reply
            return reply["body"]["leader_attempt"]

        failed = wait_for(attempt, lambda item: item["status"] == "failed")
        assert failed["attempt_id"] == initial, failed
        assert (store / "leader-prompts").read_text().splitlines() == ["kickoff"]
        (store / "allow-retry").touch()
        retry_path = f"{mission_path}/leader-retries"
        retry = {"request_id": str(uuid4()), "expected_attempt_id": initial}
        accepted = send(call, "POST", retry_path, retry, 202)
        retry_id = accepted["leader_attempt"]["attempt_id"]
        assert retry_id != initial, accepted
        done = wait_for(attempt, lambda item: item["status"] == "completed")
        assert done["attempt_id"] == retry_id and done["assistant_text"] == "Leader reply", done
        send(call, "POST", retry_path, {**retry, "request_id": str(uuid4())}, 409)

    with iroh_host(probe, library, database, plan_env=env) as (call, _):
        replay = send(call, "POST", retry_path, retry, 200)
        assert replay["leader_attempt"] == done, replay
        approved_again = send(call, "POST", approval_path, approval, 200)
        assert approved_again["mission"]["mission_id"] == mission["mission_id"], approved_again
        assert approved_again["mission"]["leader_attempt"] == done, approved_again
    assert (store / "leader-prompts").read_text().splitlines() == ["kickoff", "kickoff"]


if __name__ == "__main__":
    if len(sys.argv) != 4:
        raise SystemExit("usage: mission_leader_approval.py HOST_BINARY PROBE_BINARY LIBHOST_BLOOD_SO")
    with TemporaryDirectory(prefix="sakti-mission-leader-") as directory:
        run(*(Path(value).resolve() for value in sys.argv[1:]), Path(directory))
    print("Mission approval and Leader retry passed over Iroh and fake ACP")
