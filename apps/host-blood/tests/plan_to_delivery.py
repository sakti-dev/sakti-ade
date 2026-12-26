"""Exercise Plan, Mission approval, Specify, Build, Verify and Merge over Iroh."""
import json
import sys
import time
from collections import Counter
from pathlib import Path
from tempfile import TemporaryDirectory

from projects_parity import (
    DB_FILE,
    RustHost,
    copy_store,
    envelope,
    git,
    iroh_host,
    iroh_subscription,
    make_checkout,
)


def check_plan_to_delivery(probe, library, database, home):
    plan_request = "d1111111-1111-4111-8111-111111111111"
    proposal_request = "d2222222-2222-4222-8222-222222222222"
    approval_request = "d3333333-3333-4333-8333-333333333333"
    specify_request = "d4444444-4444-4444-8444-444444444444"
    build_request = "d5555555-5555-4555-8555-555555555555"
    merge_request = "d6666666-6666-4666-8666-666666666666"
    workspace = database.parent
    api = make_checkout(home, workspace / "api", "api baseline")
    desktop = make_checkout(home, workspace / "desktop", "desktop baseline")
    for checkout in (api, desktop):
        (checkout / "check.sh").write_text("test -f RESULT.md\n")
        git(home, "add", "check.sh", cwd=checkout)
        git(home, "commit", "-qm", "add pinned check", cwd=checkout)
    api_base = git(home, "rev-parse", "HEAD", cwd=api)
    desktop_base = git(home, "rev-parse", "HEAD", cwd=desktop)

    # One fake ACP serves every stage. Plan and Verify are tool-free; Specify
    # and Worker turns carry the managed tool transport.
    provider = workspace / "plan-to-delivery-acp"
    provider.write_text(
        f"#!{sys.executable}\n"
        + r'''
import json
import sys
import time
from pathlib import Path

root = Path(__file__).parent

def send(frame):
    print(json.dumps({"jsonrpc": "2.0", **frame}), flush=True)

def log(stage):
    with (root / "prompts.log").open("a") as handle:
        handle.write(stage + "\n")

for line in sys.stdin:
    msg = json.loads(line)
    if msg["method"] == "session/prompt":
        params = msg["params"]
        prompt = json.dumps(params)
        transport = (params.get("_meta") or {}).get("saktiTools")
        if transport:
            deliverable = next(
                (name for name in ("api-slice", "desktop-slice", "acceptance-slice")
                 if f"({name})" in prompt),
                None,
            )
            if deliverable is not None:
                log("worker:" + deliverable)
                projects = json.loads((root / "projects.json").read_text())
                if deliverable != "acceptance-slice":
                    (root / deliverable).touch()
                    deadline = time.monotonic() + 8
                    while not ((root / "api-slice").exists() and (root / "desktop-slice").exists()):
                        assert time.monotonic() < deadline, "Workers did not overlap"
                        time.sleep(0.025)
                project = projects[1 if deliverable == "desktop-slice" else 0]
                args = json.dumps({"project": project, "path": "RESULT.md", "text": deliverable + "\n"})
                code = ""
                if deliverable == "acceptance-slice":
                    code = (
                        'const prior = await workspace_read_text({project: ' + json.dumps(project)
                        + ', path: "RESULT.md"}); if (!prior.text.includes("api-slice")) throw Error("wrong base");'
                    )
                    args = json.dumps({"project": project, "path": "ACCEPTANCE.md", "text": "checked\n"})
                code += "await workspace_write_text(" + args + "); return {ok:true};"
                send({"method": transport["call"], "id": 42, "params": {
                    "sessionId": "plan-to-delivery-fixture", "binding": transport["binding"],
                    "name": "sakti_codemode", "arguments": {"code": code},
                }})
                reply = json.loads(sys.stdin.readline())
                assert reply["id"] == 42 and not reply["result"]["isError"], reply
            else:
                log("specify")
                scope = {"sessionId": "plan-to-delivery-fixture", "binding": transport["binding"]}
                send({"method": transport["list"], "id": "discover", "params": scope})
                discovery = json.loads(sys.stdin.readline())
                assert discovery["id"] == "discover", discovery
                assert discovery["result"]["tools"][0]["name"] == "sakti_codemode", discovery
                send({"method": transport["call"], "id": 43, "params": {
                    **scope, "name": "sakti_codemode", "arguments": {
                        "code": Path(__file__).with_suffix(".js").read_text(),
                    },
                }})
                reply = json.loads(sys.stdin.readline())
                assert reply["id"] == 43 and not reply["result"]["isError"], reply
                assert json.loads(reply["result"]["content"][0]["text"]) == {"verified": True}, reply
                send({"method": "session/update", "params": {
                    "sessionId": "plan-to-delivery-fixture", "update": {
                        "sessionUpdate": "agent_message_chunk",
                        "content": {"type": "text", "text": "Spec proposed"},
                    },
                }})
        elif "Verify reviewer" in prompt:
            log("verify")
            with (root / "review-prompt").open("a") as handle:
                handle.write(prompt + "\n")
            send({"method": "session/update", "params": {
                "sessionId": "plan-to-delivery-fixture", "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": {"type": "text", "text": '{"verdict":"passed","summary":"Both Projects meet the specification."}'},
                },
            }})
        else:
            log("plan")
            send({"method": "session/update", "params": {
                "sessionId": "plan-to-delivery-fixture", "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": {"type": "text", "text": "Plan covers both Projects."},
                },
            }})
    result = {
        "initialize": {"protocolVersion": 1},
        "_auth/status": {"authenticated": True, "configError": None},
        "session/new": {"sessionId": "plan-to-delivery-fixture"},
        "session/prompt": {"stopReason": "end_turn"},
    }[msg["method"]]
    send({"id": msg["id"], "result": result})
'''
    )
    provider.chmod(0o700)
    env = {
        "SAKTI_BLOOD_PLAN_DB": str(database),
        "SAKTI_BLOOD_SPECIFY": "1",
        "SAKTI_BLOOD_BUILD": "1",
        "SAKTI_BLOOD_MULTI_PROJECT": "1",
        "SAKTI_BLOOD_VERIFY": "1",
        "SAKTI_BLOOD_DATA_DIR": str(workspace),
        "SAKTI_BLOOD_VIBE_BIN": str(provider),
        "SAKTI_BLOOD_VIBE_CWD": str(workspace),
        "SAKTI_BLOOD_CODEMODE_HELPER": str(library.with_name("sakti-psychoscript-helper")),
    }

    def payload(method, path, body=None):
        return json.dumps(envelope(method, path, body)).encode()

    def expect(reply, status):
        assert reply["status"] == status, reply
        return reply["body"]

    def wait_for(call, route, phases, timeout=45):
        deadline = time.monotonic() + timeout
        while True:
            snapshot = expect(call(payload("GET", route)), 200)
            if snapshot and snapshot["phase"] in phases:
                return snapshot
            assert time.monotonic() < deadline, (route, snapshot, expect(call(payload("GET", f"{prefix}/work-slices")), 200))
            time.sleep(0.05)

    def prompt_counts():
        log = workspace / "prompts.log"
        return Counter(log.read_text().splitlines()) if log.exists() else Counter()

    document = "# Plan to delivery\n\nImplement the reviewed change across both Projects.\n"
    mission = None
    with iroh_host(probe, library, database, plan_env=env) as (call, startup):
        projects = [
            expect(call(payload("POST", "/v1/projects", {"path": str(path)})), 201)
            for path in (api, desktop)
        ]
        ids = [project["project_id"] for project in projects]
        assert len(set(ids)) == 2, ids
        (workspace / "projects.json").write_text(json.dumps(ids))

        # Plan turn scoped to both registered Projects.
        plan_body = {
            "request_id": plan_request,
            "text": "Plan both Projects",
            "project_ids": ids,
        }
        with iroh_subscription(probe, startup, 0) as receive:
            accepted = call(payload("POST", "/v1/plan/turns", plan_body))
            assert accepted["status"] == 202, accepted
            assert receive()["event"]["type"] == "turn_started"
            delta = receive()
            assert delta["event"] == {"type": "text_delta", "delta": "Plan covers both Projects."}
            terminal = receive()
            assert terminal["event"]["status"] == "completed", terminal
        saved_plan = expect(call(payload("GET", "/v1/plan")), 200)
        plan_turn = next(turn for turn in saved_plan["turns"] if turn["request_id"] == plan_request)
        assert plan_turn["status"] == "completed", plan_turn
        assert plan_turn["assistant_text"] == "Plan covers both Projects.", plan_turn
        assert sorted(entry["project_id"] for entry in plan_turn["project_scope"]) == sorted(ids), plan_turn

        # Propose a Mission from that completed Plan turn and approve revision 1.
        proposal_body = {
            "request_id": proposal_request,
            "plan_request_id": plan_request,
            "title": "Plan to delivery",
            "markdown": document,
            "project_ids": ids,
        }
        proposal = expect(call(payload("POST", "/v1/mission-proposals", proposal_body)), 202)
        canonical_ids = sorted(ids)
        bases = dict(zip(ids, (api_base, desktop_base)))
        assert proposal["revision"] == 1, proposal
        assert proposal["draft"] == {**proposal_body, "project_ids": canonical_ids}, proposal
        assert uuid_text(proposal["proposal_id"]), proposal
        assert expect(call(payload("GET", f"/v1/mission-proposals/{proposal['proposal_id']}")), 200) == proposal
        assert expect(call(payload("POST", "/v1/mission-proposals", proposal_body)), 200) == proposal
        changed_proposal = payload("POST", "/v1/mission-proposals", {**proposal_body, "title": "Changed title"})
        assert expect(call(changed_proposal), 409) == {"code": "request_id_conflict"}

        approval_body = {"request_id": approval_request, "revision": 1}
        approve_route = f"/v1/mission-proposals/{proposal['proposal_id']}/approve"
        mission = expect(call(payload("POST", approve_route, approval_body)), 202)
        assert mission["proposal_id"] == proposal["proposal_id"], mission
        assert mission["revision"] == 1 and mission["project_ids"] == canonical_ids, mission
        assert uuid_text(mission["mission_id"]), mission
        # Approval creates no Specify revision or Build.
        assert expect(call(payload("GET", f"/v1/missions/{mission['mission_id']}/specification")), 200)["current"] is None
        assert expect(call(payload("POST", approve_route, approval_body)), 200) == mission
        stale_approval = payload("POST", approve_route, {**approval_body, "request_id": "d7777777-7777-4777-8777-777777777777", "revision": 2})
        assert expect(call(stale_approval), 409) == {"code": "stale_revision"}

        # Specify turn: fake ACP reads both mounts and proposes the DAG + check.
        prefix = f"/v1/missions/{mission['mission_id']}"
        provider.with_suffix(".js").write_text(
            f"""
const api = {json.dumps(ids[0])};
const desktop = {json.dumps(ids[1])};
const a = await workspace_read_text({{project: api, path: "README.md"}});
if (!a.text.includes("api baseline")) throw Error("wrong api base");
const d = await workspace_read_text({{project: desktop, path: "README.md"}});
if (!d.text.includes("desktop baseline")) throw Error("wrong desktop base");
let outside = false;
try {{
    await workspace_read_text({{project: "d8888888-8888-4888-8888-888888888888", path: "README.md"}});
}} catch (error) {{ outside = String(error).includes("unknown_project"); }}
if (!outside) throw Error("ungranted Project was not refused");
const markdown = {json.dumps(document)};
await workspace_write_text({{project: api, path: "SPEC.md", text: markdown}});
const proposal = await specify_propose({{
    markdown,
    projects: [api, desktop],
    deliverables: [
        {{id: "api-slice", title: "API", project_id: api, requires: [], reference_ids: []}},
        {{id: "desktop-slice", title: "Desktop", project_id: desktop, requires: [], reference_ids: []}},
        {{id: "acceptance-slice", title: "Acceptance", project_id: api,
          requires: ["api-slice", "desktop-slice"], reference_ids: []}},
    ],
    verification_check: {{script: "check.sh", source: "pinned_base"}},
}});
if (proposal.revision !== 1) throw Error("unexpected revision");
return {{verified: true}};
"""
        )
        specify_turn = {
            "request_id": specify_request,
            "text": "Write the specification",
        }
        with iroh_subscription(probe, startup, 0, scope="specify", conversation=mission["mission_id"]) as receive:
            accepted = call(payload("POST", f"{prefix}/turns", specify_turn))
            assert accepted["status"] == 202, accepted
            assert receive()["event"]["type"] == "turn_started"
            delta = receive()
            assert delta["event"] == {"type": "text_delta", "delta": "Spec proposed"}, delta
            specify_terminal = receive()
            assert specify_terminal["event"]["status"] == "completed", specify_terminal
        durable_turn = expect(call(payload("POST", f"{prefix}/turns", specify_turn)), 200)
        assert durable_turn["request_id"] == specify_request and durable_turn["status"] == "completed", durable_turn
        assert durable_turn["assistant_text"] == "Spec proposed", durable_turn
        specification = expect(call(payload("GET", f"{prefix}/specification")), 200)
        review = specification["current"]
        assert review["revision"] == 1 and not review["confirmed"], review
        proposed = review["proposal"]
        assert proposed["markdown"] == document, proposed
        assert proposed["projects"] == canonical_ids, proposed
        assert [item["id"] for item in proposed["deliverables"]] == [
            "api-slice", "desktop-slice", "acceptance-slice",
        ], proposed
        assert proposed["deliverables"][2]["requires"] == ["api-slice", "desktop-slice"], proposed
        check = proposed["verification_check"]
        assert check["script"] == "check.sh" and check.get("source", "pinned_base") == "pinned_base", proposed

    # Restart before confirming. Exact replay survives restart; stale revisions do not.
    with iroh_host(probe, library, database, plan_env=env) as (call, startup):
        assert expect(call(payload("GET", f"/v1/mission-proposals/{proposal['proposal_id']}")), 200) == proposal
        assert expect(call(payload("POST", "/v1/mission-proposals", proposal_body)), 200) == proposal
        assert expect(call(payload("POST", approve_route, approval_body)), 200) == mission
        assert expect(call(payload("GET", f"{prefix}/specification")), 200) == specification
        assert expect(call(payload("POST", f"{prefix}/turns", specify_turn)), 200) == durable_turn

        approval_route = f"{prefix}/specification/approval"
        stale = payload("POST", approval_route, {"revision": 2})
        assert expect(call(stale), 409) == {"code": "stale_revision"}
        confirm = payload("POST", approval_route, {"revision": 1})
        approved = expect(call(confirm), 200)
        assert approved["confirmed"] and approved["revision"] == 1, approved
        assert expect(call(confirm), 200) == approved
        assert expect(call(payload("GET", f"{prefix}/specification")), 200)["approved_revision"] == 1

        # Existing multi-Project Build, Verify and Merge routes through Done.
        build_body = {"request_id": build_request, "revision": 1}
        graph = expect(call(payload("POST", f"{prefix}/build", build_body)), 202)
        assert graph["mission_id"] == mission["mission_id"] and graph["revision"] == 1, graph
        assert [project["project_id"] for project in graph["projects"]] == canonical_ids, graph
        assert [project["base_commit"] for project in graph["projects"]] == [bases[pid] for pid in canonical_ids], graph
        assert expect(call(payload("POST", f"{prefix}/build", build_body)), 200) == graph
        assert expect(call(payload("POST", f"{prefix}/build", {"request_id": "d9999999-9999-4999-8999-999999999999", "revision": 2})), 409) == {"code": "stale_state"}

        verified = wait_for(call, f"{prefix}/verify", {"in_review", "verify_blocked", "changes_requested"})
        assert verified["phase"] == "in_review", verified
        review_view = verified["review"]
        assert [pin["project"]["project_id"] for pin in review_view["projects"]] == canonical_ids
        slices = expect(call(payload("GET", f"{prefix}/work-slices")), 200)
        assert [item["slice"]["state"] for item in slices] == ["integrated"] * 3, slices
        assert slices[2]["base_commit"] == slices[0]["integrated_commit"], slices
        with iroh_subscription(probe, startup, 0, scope="worker", conversation=graph["build_id"]) as receive:
            events = [receive() for _ in range(6)]
        assert [event["seq"] for event in events] == list(range(1, 7)), events
        assert [event["event"]["type"] for event in events[:2]] == ["turn_started", "turn_started"], events
        assert events[4]["turn_id"] == slices[2]["slice"]["attempt_id"], events
        assert events[5]["turn_id"] == events[4]["turn_id"], events
        assert git(home, "rev-parse", "HEAD", cwd=api) == api_base
        assert git(home, "rev-parse", "HEAD", cwd=desktop) == desktop_base

        merge_body = {"request_id": merge_request, "review_id": review_view["review_id"]}
        assert expect(call(payload("POST", f"{prefix}/merge", merge_body)), 202) == {"request_id": merge_request}
        done = wait_for(call, f"{prefix}/merge", {"blocked", "stale", "done"})
        assert done["phase"] == "done" and [item["project_id"] for item in done["merged"]] == canonical_ids, done
        assert expect(call(payload("GET", f"{prefix}/verify")), 200)["phase"] == "done"
        assert expect(call(payload("GET", f"{prefix}/merge")), 200) == done
        assert (api / "RESULT.md").read_text() == "api-slice\n"
        assert (api / "ACCEPTANCE.md").read_text() == "checked\n"
        assert (desktop / "RESULT.md").read_text() == "desktop-slice\n"
        assert not (api / "SPEC.md").exists()
        prompts_before_replay = prompt_counts()
        assert prompts_before_replay == Counter({
            "plan": 1, "specify": 1, "verify": 1,
            "worker:api-slice": 1, "worker:desktop-slice": 1, "worker:acceptance-slice": 1,
        }), prompts_before_replay
        review_prompts = (workspace / "review-prompt").read_text().splitlines()
        assert len(review_prompts) == 1 and "api-slice" in review_prompts[0] and "desktop-slice" in review_prompts[0], review_prompts

    # Replay every durable write after another restart without extra work or receipts.
    with iroh_host(probe, library, database, plan_env=env) as (call, startup):
        assert expect(call(payload("GET", f"/v1/mission-proposals/{proposal['proposal_id']}")), 200) == proposal
        assert expect(call(payload("GET", f"{prefix}/specification")), 200)["current"] == approved
        assert expect(call(payload("GET", f"{prefix}/verify")), 200)["phase"] == "done"
        assert expect(call(payload("GET", f"{prefix}/merge")), 200) == done
        assert expect(call(payload("GET", f"{prefix}/work-slices")), 200) == slices
        assert expect(call(payload("POST", "/v1/mission-proposals", proposal_body)), 200) == proposal
        assert expect(call(payload("POST", approve_route, approval_body)), 200) == mission
        assert expect(call(payload("POST", approval_route, {"revision": 1})), 200) == approved
        assert expect(call(payload("POST", f"{prefix}/build", build_body)), 200) == graph
        assert expect(call(payload("POST", f"{prefix}/merge", merge_body)), 200) == {"request_id": merge_request}
        assert prompt_counts() == prompts_before_replay
        assert len((workspace / "review-prompt").read_text().splitlines()) == 1
        assert git(home, "rev-parse", "HEAD", cwd=api) != api_base
        assert git(home, "rev-parse", "HEAD", cwd=desktop) != desktop_base
        landing_by_project = {item["project_id"]: item["commit"] for item in done["merged"]}
        for project_id, checkout in zip(ids, (api, desktop)):
            witness = f"refs/sakti/mission-merge/{merge_request}/{project_id}"
            assert git(home, "rev-parse", witness, cwd=checkout) == landing_by_project[project_id]
            assert git(home, "rev-parse", "HEAD", cwd=checkout) == landing_by_project[project_id]

    print("Plan-to-delivery Iroh passed: Plan, Mission approval, Specify DAG, Build, Verify, Merge, replay and restart")


def uuid_text(value):
    return (
        isinstance(value, str)
        and len(value) == 36
        and value[8] == "-"
        and value[13] == "-"
        and value[18] == "-"
        and value[23] == "-"
        and value[14] == "4"
    )


def run_plan_to_delivery(host, probe, library, root):
    home = root / "plan-delivery-home"
    home.mkdir()
    baseline = root / "plan-delivery-baseline"
    with RustHost(host, baseline):
        pass
    database = copy_store(baseline, root / "blood-plan-delivery") / DB_FILE
    check_plan_to_delivery(probe, library, database, home)


if __name__ == "__main__":
    if len(sys.argv) != 4:
        raise SystemExit("usage: plan_to_delivery.py HOST_BINARY PROBE_BINARY LIBHOST_BLOOD_SO")
    host, probe, library = (Path(value).resolve() for value in sys.argv[1:])
    with TemporaryDirectory(prefix="sakti-plan-delivery-e2e-") as root:
        run_plan_to_delivery(host, probe, library, Path(root))
