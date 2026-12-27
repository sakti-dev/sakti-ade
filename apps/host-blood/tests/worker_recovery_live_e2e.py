"""Live Worker recovery acceptance over Iroh with disposable state.

Entry points:

    python3 apps/host-blood/tests/worker_recovery_live_e2e.py \\
        HOST_BINARY PROBE_BINARY LIBHOST_BLOOD_SO

    from worker_recovery_live_e2e import run
    run(host_binary, probe_binary, library, root)

Assumptions:

- ``HOST_BINARY`` is the Rust Host, used only to create a migrated baseline
  ``host.sqlite3`` exactly as in ``legacy_integration_retry.py``.  The Blood
  Host is always started through ``iroh_host --serve`` on a copied store.
- The pinned Blood library exposes the Worker recovery dispatcher symbols and
  runs the Worker recovery scheduler on ``sakti_iroh_plan_tick`` mode ``5``
  when ``SAKTI_BLOOD_PLAN_DB`` is present.  The parent owns that wiring; this
  fixture adds no test hook and pre-seeds no recovery notice, so the Host must
  scan, claim, reserve, launch, and publish the notice itself.
- The fixture supplies fake ACP through ``SAKTI_BLOOD_VIBE_BIN`` and uses
  the Psychoscript helper beside the Blood library to submit recovery advice.
- The fixture prepares an owned, empty ``<data>/leader-cwd`` directory with
  mode 0700, matching the private cwd base the Worker Assessment reservation
  resolves.  All Git repositories, worktrees, provider logs, and SQLite state
  live under the caller's disposable temp directory.
- The seeded Worker rows follow the Rust-format authority fixture in
  ``src/transport/__test__/worker_recovery_assessment_tests.blood``: approved
  selection, specification and graph, failed Worker attempt version 2, build
  phase version 2, controlled run generation 1, and complete authorized dirty
  worktree evidence.  The expected advice is the same ``ask_user`` document.
"""

import json
import os
import sqlite3
import sys
import time
import uuid
from pathlib import Path
from tempfile import TemporaryDirectory

from projects_parity import DB_FILE, RustHost, copy_store, envelope, git, iroh_host


SLICE_ID = "slice-1"
ERROR_CODE = "dirty_worktree"
LAST_REPLY = "The build failed with a dirty worktree."
WORKER_OUTPUT = "Evidence reviewed."
SELECTION_JSON = (
    '{"configuration":{"agent_id":"vibe","model":null,"options":{}},'
    '"profile_id":null}'
)
ADVICE_JSON = (
    '{"action":"ask_user","reason":"Review test results.","suggested_direction":null}'
)
ADVICE = {
    "action": "ask_user",
    "reason": "Review test results.",
    "suggested_direction": None,
}
READY_TIMEOUT = 30.0
RESTART_SETTLE_SECONDS = 1.2

ACP_SCRIPT = r'''#!__PYTHON__
import json
import os
import sys
from pathlib import Path

LOG = Path(__LOG__)


def log_path(suffix):
    return Path(str(LOG) + suffix)


def send(frame):
    sys.stdout.write(json.dumps(frame, separators=(",", ":")) + "\n")
    sys.stdout.flush()


def read():
    line = sys.stdin.readline()
    if not line:
        raise SystemExit(0)
    return json.loads(line)


with log_path(".spawns").open("a") as handle:
    handle.write(str(os.getpid()) + "\n")

for raw in sys.stdin:
    message = json.loads(raw)
    method = message.get("method")
    if method == "initialize":
        send({"jsonrpc": "2.0", "id": message["id"],
              "result": {"protocolVersion": 1}})
    elif method == "_auth/status":
        send({"jsonrpc": "2.0", "id": message["id"],
              "result": {"authenticated": True, "configError": None}})
    elif method == "session/new":
        log_path(".session").write_text(raw)
        cwd = Path(message["params"]["cwd"])
        stat = cwd.stat()
        log_path(".cwd").write_text(json.dumps({
            "cwd": str(cwd),
            "mode": stat.st_mode & 0o777,
            "entries": len(list(cwd.iterdir())),
        }))
        send({"jsonrpc": "2.0", "id": message["id"],
              "result": {"sessionId": "fake-session"}})
    elif method == "session/set_model":
        model = message["params"].get("modelId", "fake-model")
        send({"jsonrpc": "2.0", "id": message["id"],
              "result": {"currentModelId": model}})
    elif method == "session/set_config_option":
        send({"jsonrpc": "2.0", "id": message["id"],
              "result": {"configOptions": []}})
    elif method == "session/prompt":
        log_path(".pid").write_text(str(os.getpid()))
        with log_path(".launches").open("a") as handle:
            handle.write("x")
        log_path(".prompt").write_text(raw)
        params = message["params"]
        transport = params["_meta"]["saktiTools"]
        scope = {"sessionId": "fake-session", "binding": transport["binding"]}
        send({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": "fake-session",
                "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": {"type": "text", "text": __OUTPUT__},
                },
            },
        })
        send({"jsonrpc": "2.0", "id": 19, "method": transport["list"],
              "params": scope})
        log_path(".list").write_text(json.dumps(read()))
        send({
            "jsonrpc": "2.0",
            "id": 20,
            "method": transport["call"],
            "params": {
                **scope,
                "name": "sakti_codemode",
                "arguments": {"code": __CODE__},
            },
        })
        log_path(".call").write_text(json.dumps(read()))
        send({"jsonrpc": "2.0", "id": message["id"],
              "result": {"stopReason": "end_turn"}})
    elif method == "session/cancel":
        continue
'''

def write_program(path, source, **replacements):
    for key, value in replacements.items():
        source = source.replace(key, value)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(source, encoding="utf-8")
    path.chmod(0o700)
    return path


def install_fake_acp(root):
    fixtures = root / "fixtures"
    fixtures.mkdir(mode=0o700)
    log = root / "provider"
    acp = write_program(
        fixtures / "fake-acp",
        ACP_SCRIPT,
        __PYTHON__=str(sys.executable),
        __LOG__=repr(str(log)),
        __OUTPUT__=json.dumps(WORKER_OUTPUT),
        __CODE__=repr(
            "return await tool_call({name:'assessment.submit_worker_recovery_advice',"
            f"arguments:{ADVICE_JSON}}});"
        ),
    )
    return acp, log


def prepare_repository(root):
    home = root / "home"
    home.mkdir()
    repo = root / "repo"
    repo.mkdir()
    git(home, "init", "--initial-branch=main", cwd=repo)
    (repo / "README.md").write_text("baseline\n", encoding="utf-8")
    git(home, "add", "README.md", cwd=repo)
    git(home, "commit", "-m", "baseline", cwd=repo)
    base = git(home, "rev-parse", "HEAD", cwd=repo)
    return home, repo, base


def seed_failed_worker(database, repo, base):
    mission, project, build, attempt, proposal, run_op, graph_op = (
        str(uuid.uuid4()) for _ in range(7)
    )
    branches = {
        "mission": f"sakti/m/{mission}/{project}",
        "worker": f"sakti/w/{mission}/{attempt}",
    }
    mission_tree = repo / "data" / "missions" / mission / "worktrees" / project
    worker_tree = repo / "data" / "missions" / mission / "workers" / attempt
    home = repo.parent / "home"
    git(
        home, "worktree", "add", "-b", branches["mission"],
        str(mission_tree), base, cwd=repo,
    )
    git(
        home, "worktree", "add", "-b", branches["worker"],
        str(worker_tree), base, cwd=repo,
    )

    brief = json.dumps({
        "title": "Fix",
        "objective": "Fix it",
        "constraints": [],
        "acceptance_criteria": ["works"],
        "exploration_ids": [],
    })
    content = {
        "markdown": "Spec",
        "projects": [{"project_id": project, "markdown": "Appendix"}],
    }
    content_json = json.dumps(content)
    specification = json.dumps({
        "mission_id": mission,
        "revision": 1,
        "origin": "leader",
        "source_turn_id": "turn-1",
        "content": content,
    })
    project_json = json.dumps({
        "project_id": project,
        "name": "Project",
        "base_branch": "refs/heads/main",
        "base_commit": base,
    })
    location = json.dumps({
        "root": str(repo),
        "common": str(repo / ".git"),
        "root_id": "1:1",
        "common_id": "1:2",
    })
    graph = json.dumps({
        "slices": [{
            "id": SLICE_ID,
            "project_id": project,
            "title": "Check feature",
            "objective": "Do work",
            "depends_on": [],
        }],
    })

    with sqlite3.connect(database) as db:
        db.execute(
            "INSERT INTO projects(project_id,name,root_path,common_dir) "
            "VALUES(?,'legacy',?,?)",
            (project, str(repo), str(repo / ".git")),
        )
        db.execute(
            "INSERT INTO mission_proposals(proposal_id,origin_id,current_revision) "
            "VALUES(?,?,1)",
            (proposal, proposal),
        )
        db.execute(
            "INSERT INTO mission_revisions(proposal_id,revision,draft_json,evidence_json) "
            "VALUES(?,1,?,'{}')",
            (proposal, json.dumps({"title": "Fix", "objective": "Fix it"})),
        )
        db.execute(
            "INSERT INTO mission_approvals(sequence,mission_id,proposal_id,revision,"
            "conversation_id,brief_json,selection_json) "
            "VALUES(1,?,?,1,?,?,?)",
            (mission, proposal, proposal, brief, SELECTION_JSON),
        )
        db.execute(
            "INSERT INTO mission_members(mission_id,ordinal,project_id,project_json) "
            "VALUES(?,0,?,?)",
            (mission, project, project_json),
        )
        db.execute(
            "INSERT INTO mission_delivery_gate(mission_id,spec_revision,"
            "approved_revision,build_id) VALUES(?,1,1,?)",
            (mission, build),
        )
        db.execute(
            "INSERT INTO build_authorizations(build_id,mission_id,revision,"
            "specification,state) VALUES(?,?,1,?,'ready')",
            (build, mission, specification),
        )
        db.execute(
            "INSERT INTO build_members(build_id,project_id,base_branch,base_commit,"
            "branch,location,directory_id,path,state) "
            "VALUES(?,?,'refs/heads/main',?,?,?,'1:1',?,'ready')",
            (
                build, project, base, branches["mission"], location,
                str(mission_tree),
            ),
        )
        db.execute(
            "INSERT INTO specify_turns(turn_id,mission_id,request_id,prompt,"
            "selection,revision_at_submit,state,reply,error,cancel_requested) "
            "VALUES('turn-1',?,?,'Write spec',?,0,'completed','',NULL,0)",
            (mission, str(uuid.uuid4()), SELECTION_JSON),
        )
        db.execute(
            "INSERT INTO specify_revisions(mission_id,revision,origin,"
            "source_turn_id,content) VALUES(?,1,'leader','turn-1',?)",
            (mission, content_json),
        )
        db.execute(
            "INSERT INTO specify_approvals(mission_id,revision) VALUES(?,1)",
            (mission,),
        )
        db.execute(
            "INSERT INTO slice_generations(build_id,operation_id,state,graph) "
            "VALUES(?,?,'ready',?)",
            (build, graph_op, graph),
        )
        db.execute(
            "INSERT INTO lifecycle_state(build_id,phase,round,version,review_id,"
            "resume_required,blocker) VALUES(?,'build',1,2,NULL,0,NULL)",
            (build,),
        )
        db.execute(
            "INSERT INTO slice_attempts(build_id,slice_id,project_id,attempt_id,"
            "base_commit,branch,path,directory_id,state,error_code) "
            "VALUES(?,?,?,?,?,?,?,'1:1','prepared',NULL)",
            (
                build, SLICE_ID, project, attempt, base, branches["worker"],
                str(worker_tree),
            ),
        )
        db.execute(
            "INSERT INTO lifecycle_worker_attempts(attempt_id,build_id,slice_id,"
            "project_id,base_commit,branch,path,directory_id,state,version,"
            "permission_mode,error_code) "
            "VALUES(?,?,?,?,?,?,?,'1:1','failed',2,'full_access',?)",
            (
                attempt, build, SLICE_ID, project, base, branches["worker"],
                str(worker_tree), ERROR_CODE,
            ),
        )
        db.execute(
            "INSERT INTO lifecycle_current_workers(build_id,slice_id,project_id,"
            "attempt_id) VALUES(?,?,?,?)",
            (build, SLICE_ID, project, attempt),
        )
        db.execute(
            "INSERT INTO worker_control(attempt_id,selection_json,intent,"
            "checkpoint,permission_id,safe) VALUES(?,?,NULL,NULL,NULL,1)",
            (attempt, SELECTION_JSON),
        )
        db.execute(
            "INSERT INTO worker_runs(operation_id,attempt_id,generation,dispatch,"
            "reaped,process_group,error_code,output) "
            "VALUES(?,?,1,'dispatched',1,4242,?,?)",
            (run_op, attempt, ERROR_CODE, LAST_REPLY),
        )
    return {
        "mission": mission,
        "project": project,
        "build": build,
        "attempt": attempt,
        "base": base,
        "branches": branches,
    }


def recovery_route(mission, attempt):
    return (
        f"/v1/missions/{mission}/work-slices/{SLICE_ID}/attempts/{attempt}/recovery"
    )


def wait_for_ready(call, request):
    deadline = time.monotonic() + READY_TIMEOUT
    while True:
        reply = call(request)
        if reply["status"] == 200:
            body = reply["body"]
            if body["state"] == "ready":
                return reply
            assert body["state"] in {"none", "queued", "dispatching"}, reply
        else:
            assert reply == {
                "status": 503,
                "body": {"code": "store_unavailable"},
            }, reply
        assert time.monotonic() < deadline, reply
        time.sleep(0.08)


def log_path(log, suffix):
    return Path(str(log) + suffix)


def check_provider_fixture(log, data_dir):
    spawns = log_path(log, ".spawns").read_text().splitlines()
    assert len(spawns) == 1, spawns
    assert log_path(log, ".launches").read_text() == "x"

    session_line = json.loads(log_path(log, ".session").read_text())
    assert session_line["method"] == "session/new", session_line
    cwd = session_line["params"]["cwd"]
    cwd_check = json.loads(log_path(log, ".cwd").read_text())
    assert cwd_check == {"cwd": cwd, "mode": 0o700, "entries": 0}, cwd_check

    prompt_line = json.loads(log_path(log, ".prompt").read_text())
    blocks = prompt_line["params"]["prompt"]
    assert len(blocks) == 1 and blocks[0]["type"] == "text", prompt_line
    prompt = blocks[0]["text"]
    packet = json.dumps({
        "error_code": ERROR_CODE,
        "title": "Check feature",
        "dependencies": [],
        "last_reply": LAST_REPLY,
    }, separators=(",", ":"))
    assert prompt.endswith(packet), prompt
    assert "Assess the failed Worker attempt" in prompt, prompt
    assert "assessment.submit_worker_recovery_advice" in prompt, prompt
    assert "dirty_worktree" in prompt, prompt
    assert LAST_REPLY in prompt, prompt

    list_reply = json.loads(log_path(log, ".list").read_text())
    tools = list_reply["result"]["tools"]
    assert [tool["name"] for tool in tools] == ["sakti_codemode"], list_reply
    assert "assessment.submit_worker_recovery_advice" in tools[0]["description"], (
        list_reply
    )
    assert "assessment.submit_merge_candidate" not in json.dumps(tools)

    call_reply = json.loads(log_path(log, ".call").read_text())
    result = call_reply["result"]
    assert result["isError"] is False, call_reply
    assert json.loads(result["content"][0]["text"]) == {"submitted": True}, (
        call_reply
    )

    pid = log_path(log, ".pid").read_text()
    assert pid and not Path("/proc", pid).exists(), pid
    return cwd


def check_persisted_recovery(database, ids):
    with sqlite3.connect(database) as db:
        notices = db.execute(
            "SELECT notice_id,attempt_id,worker_version,phase_version,"
            "error_code,state,advice_json FROM worker_recovery_notices"
        ).fetchall()
        assert len(notices) == 1, notices
        notice, attempt, worker_version, phase_version, error_code, state, raw = (
            notices[0]
        )
        assert attempt == ids["attempt"], notices
        assert worker_version == 2 and phase_version == 2, notices
        assert error_code == ERROR_CODE, notices
        assert state == "ready" and raw == ADVICE_JSON, notices

        sessions = db.execute(
            "SELECT id,parent,kind,mission,selection,active FROM assessment_sessions"
        ).fetchall()
        assert len(sessions) == 1, sessions
        session, parent, kind, mission, selection, active = sessions[0]
        assert parent == notice and kind == "worker", sessions
        assert mission == ids["mission"], sessions
        assert selection == SELECTION_JSON, sessions

        attempts = db.execute(
            "SELECT id,session,previous,state,partial,submission "
            "FROM assessment_attempts"
        ).fetchall()
        assert len(attempts) == 1, attempts
        attempt_id, session_ref, previous, attempt_state, partial, submission = (
            attempts[0]
        )
        assert session_ref == session and active == attempt_id, attempts
        assert previous is None, attempts
        assert attempt_state == "completed", attempts
        assert partial == WORKER_OUTPUT, attempts
        assert submission == ADVICE_JSON, attempts

        advisories = db.execute("SELECT count(*) FROM assessment_advisories").fetchone()
        assert advisories == (0,), advisories
        worker = db.execute(
            "SELECT state,version,error_code FROM lifecycle_worker_attempts "
            "WHERE attempt_id=?",
            (ids["attempt"],),
        ).fetchone()
        assert worker == ("failed", 2, ERROR_CODE), worker
    return {
        "notice": notice,
        "session": session,
        "attempt": attempt_id,
    }


def run(host, probe, library, root):
    with RustHost(host, root / "baseline"):
        pass
    database = copy_store(root / "baseline", root / "blood") / DB_FILE
    data_dir = database.parent
    leader_cwd = data_dir / "leader-cwd"
    leader_cwd.mkdir(mode=0o700)

    acp, log = install_fake_acp(root)
    helper = library.with_name("sakti-psychoscript-helper")
    assert helper.is_file(), helper
    _, repo, base = prepare_repository(root)
    ids = seed_failed_worker(database, repo, base)

    env = {
        "SAKTI_BLOOD_PLAN_DB": str(database),
        "SAKTI_BLOOD_BUILD": "1",
        "SAKTI_BLOOD_MULTI_PROJECT": "1",
        "SAKTI_BLOOD_DATA_DIR": str(data_dir),
        "SAKTI_BLOOD_VIBE_BIN": str(acp),
        "SAKTI_BLOOD_VIBE_CWD": str(data_dir),
        "SAKTI_BLOOD_CODEMODE_HELPER": str(helper),
    }
    route = recovery_route(ids["mission"], ids["attempt"])
    request = json.dumps(envelope("GET", route)).encode("utf-8")

    with iroh_host(probe, library, database, plan_env=env) as (call, _):
        ready_reply = wait_for_ready(call, request)
        assert len(log_path(log, ".spawns").read_text().splitlines()) == 1

        cwd = check_provider_fixture(log, data_dir)
        persisted = check_persisted_recovery(database, ids)
        assert cwd == str(leader_cwd / persisted["session"]), cwd

        expected_body = {
            "attempt_id": ids["attempt"],
            "state": "ready",
            "advice": ADVICE,
            "assessment_attempts": [{
                "attempt_id": persisted["attempt"],
                "previous_attempt_id": None,
                "state": "completed",
                "text": WORKER_OUTPUT,
            }],
        }
        assert ready_reply == {"status": 200, "body": expected_body}, ready_reply

    with iroh_host(probe, library, database, plan_env=env) as (call, _):
        assert call(request) == ready_reply
        time.sleep(RESTART_SETTLE_SECONDS)
        assert call(request) == ready_reply
        assert check_persisted_recovery(database, ids) == persisted
        assert len(log_path(log, ".spawns").read_text().splitlines()) == 1
        assert log_path(log, ".launches").read_text() == "x"

    assert len(log_path(log, ".spawns").read_text().splitlines()) == 1
    assert log_path(log, ".launches").read_text() == "x"
    print(
        "Worker recovery live Iroh passed: frozen prompt and private cwd, "
        "submitted advice, ready public route, and restart replay without a second provider"
    )


if __name__ == "__main__":
    if len(sys.argv) != 4:
        raise SystemExit(
            "usage: worker_recovery_live_e2e.py HOST_BINARY PROBE_BINARY "
            "LIBHOST_BLOOD_SO"
        )
    with TemporaryDirectory(prefix="sakti-worker-recovery-live-") as directory:
        run(
            *(Path(value).resolve() for value in sys.argv[1:]),
            Path(directory),
        )
