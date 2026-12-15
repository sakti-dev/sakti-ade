"""Reproducible disposable single-Project Mission driver for shipping sakti-host.

Requires SAKTI_CODEX_MISSION_LIVE=1, real user-systemd cgroup v2, and a locally
configured Codex login. Never seeds SQL, never fakes peers, and never prints
credentials, prompts, transcripts, or raw wire frames. Invokes codex_mission.py
both before and after an operator restart of the shipping Host binary.
"""
from contextlib import closing
import hashlib
import http.client
import json
import os
from pathlib import Path
import shutil
import signal
import sqlite3
import subprocess
import sys
import tempfile
import time
import uuid


def check(cond, msg="check failed"):
    if not cond:
        raise RuntimeError(msg)


def git(repo, *args):
    env = {
        "PATH": os.environ["PATH"],
        "GIT_CONFIG_NOSYSTEM": "1",
        "GIT_CONFIG_GLOBAL": "/dev/null",
        "GIT_TERMINAL_PROMPT": "0",
    }
    res = subprocess.run(
        ["git", "-C", str(repo), *args],
        check=True,
        env=env,
        capture_output=True,
        text=True,
        timeout=15,
    )
    return res.stdout.strip()


def http_json(port, method, path, body=None, expect=None):
    payload = None if body is None else json.dumps(body).encode("utf-8")
    headers = {"Content-Type": "application/json"} if payload is not None else {}
    with closing(http.client.HTTPConnection("127.0.0.1", port, timeout=120)) as conn:
        conn.request(method, path, body=payload, headers=headers)
        resp = conn.getresponse()
        raw = resp.read(2 * 1024 * 1024)
    data = json.loads(raw) if raw else None
    if expect is not None:
        allowed = (expect,) if isinstance(expect, int) else tuple(expect)
        if resp.status not in allowed:
            code = data.get("code") if isinstance(data, dict) else None
            raise RuntimeError(
                f"{method} {path} returned HTTP {resp.status} (code={code}), expected {allowed}"
            )
    return resp.status, data


def poll(port, path, pred, timeout_s, desc):
    deadline = time.monotonic() + timeout_s
    last = None
    while time.monotonic() < deadline:
        _, last = http_json(port, "GET", path, expect=200)
        if pred(last):
            return last
        time.sleep(0.5)
    raise RuntimeError(f"timed out waiting for {desc}; last_keys={list(last.keys()) if isinstance(last, dict) else type(last).__name__}")


def start_host(host_bin, data_dir, log_path):
    log_file = open(log_path, "wb")
    proc = subprocess.Popen(
        [str(host_bin)],
        stdout=subprocess.DEVNULL,
        stderr=log_file,
        env={
            **{
                k: v
                for k, v in os.environ.items()
                if k not in (
                    "OPENAI_API_KEY",
                    "ANTHROPIC_API_KEY",
                    "MISTRAL_API_KEY",
                    "GEMINI_API_KEY",
                    "OPENROUTER_API_KEY",
                    "SAKTI_VIBE_ACP_BIN",
                    "SAKTI_PI_ACP_BIN",
                )
            },
            "SAKTI_HOST_DATA_DIR": str(data_dir),
            "SAKTI_HOST_ADDR": "127.0.0.1:0",
        },
    )
    deadline = time.monotonic() + 30.0
    port = None
    while time.monotonic() < deadline:
        if proc.poll() is not None:
            log_file.close()
            raise RuntimeError(f"sakti-host exited early with code {proc.returncode}")
        try:
            text = Path(log_path).read_text(encoding="utf-8", errors="replace")
        except OSError:
            text = ""
        for line in text.splitlines():
            try:
                rec = json.loads(line)
            except json.JSONDecodeError:
                continue
            fields = rec.get("fields", {})
            if fields.get("event") == "host_started":
                addr = fields.get("address", "")
                if ":" in addr:
                    port = int(addr.rsplit(":", 1)[1])
                    break
        if port is not None:
            break
        time.sleep(0.1)
    if port is None:
        proc.terminate()
        proc.wait(timeout=10)
        log_file.close()
        raise RuntimeError("timed out waiting for host_started")
    return proc, port, log_file


def stop_host(proc, log_file):
    if proc.poll() is None:
        proc.send_signal(signal.SIGTERM)
        try:
            proc.wait(timeout=20)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=5)
    log_file.close()


def rollout_tool_summary(data_dir):
    counts = {"code_mode_exec": 0, "direct_exec_command": 0, "other_tools": 0}
    for path in Path(data_dir).rglob("*.jsonl"):
        try:
            lines = path.read_text(encoding="utf-8", errors="replace").splitlines()
        except OSError:
            continue
        for line in lines:
            try:
                v = json.loads(line)
            except json.JSONDecodeError:
                continue
            if v.get("type") != "response_item":
                continue
            p = v.get("payload", {})
            ptype = p.get("type")
            name = p.get("name")
            if ptype in ("function_call", "custom_tool_call"):
                if name == "exec":
                    counts["code_mode_exec"] += 1
                elif name == "exec_command":
                    counts["direct_exec_command"] += 1
                else:
                    counts["other_tools"] += 1
    return counts


def run_checker(checker, data_dir, repo_dir, port, mid, worker_oid, merged_oid):
    env = dict(os.environ)
    env["SAKTI_CODEX_MISSION_LIVE"] = "1"
    res = subprocess.run(
        [
            sys.executable,
            "-I",
            str(checker),
            str(data_dir),
            str(repo_dir),
            str(port),
            mid,
            worker_oid,
            merged_oid,
        ],
        env=env,
        capture_output=True,
        text=True,
        timeout=30,
    )
    if res.returncode != 0:
        raise RuntimeError(f"codex_mission.py failed ({res.returncode}): {res.stderr.strip() or res.stdout.strip()}")
    return res.stdout.strip()


def main():
    check(os.getenv("SAKTI_CODEX_MISSION_LIVE") == "1", "set SAKTI_CODEX_MISSION_LIVE=1")
    repo_root = Path(__file__).resolve().parents[4]
    host_bin = Path(os.getenv("SAKTI_HOST_BIN") or (repo_root / "target/debug/sakti-host")).resolve(strict=True)
    checker = (Path(__file__).resolve().parent / "codex_mission.py").resolve(strict=True)
    model = os.getenv("SAKTI_CODEX_MISSION_MODEL", "gpt-6-luna")
    effort = os.getenv("SAKTI_CODEX_MISSION_EFFORT", "low")
    codex_bin = shutil.which("codex")
    check(codex_bin is not None, "installed codex binary must be on PATH")
    codex_version = subprocess.run(
        [codex_bin, "--version"], check=True, capture_output=True, text=True, timeout=10
    ).stdout.strip()

    auth_path = Path(os.getenv("CODEX_HOME") or (Path.home() / ".codex")) / "auth.json"
    auth_sha_before = hashlib.sha256(auth_path.read_bytes()).hexdigest()

    tmp_root = Path(tempfile.mkdtemp(prefix="sakti-codex-mission-")).resolve(strict=True)
    os.chmod(tmp_root, 0o700)
    keep = os.getenv("SAKTI_CODEX_MISSION_KEEP") == "1"
    data_dir = tmp_root / "data"
    repo_dir = tmp_root / "repo"
    data_dir.mkdir(mode=0o700)
    repo_dir.mkdir(mode=0o700)
    proc = None
    log_file = None

    try:
        git(repo_dir, "init", "-b", "main")
        git(repo_dir, "config", "user.name", "Sakti Mission Fixture")
        git(repo_dir, "config", "user.email", "mission@sakti.local")
        (repo_dir / "status.txt").write_text("v1\n", encoding="utf-8")
        git(repo_dir, "add", "status.txt")
        git(repo_dir, "commit", "-m", "Initial status v1")
        base_oid = git(repo_dir, "rev-parse", "HEAD")

        proc, port1, log_file = start_host(host_bin, data_dir, tmp_root / "host1.ndjson")

        # 1. Probe Codex & configure Plan / Default / Verify selections.
        _, probe = http_json(port1, "POST", "/v1/agents/codex/probe", expect=200)
        check(probe.get("status") == "ready", f"codex probe not ready: {probe.get('status')}")
        models = [m["model_id"] for m in (probe.get("catalog") or {}).get("models", [])]
        check(model in models, f"model {model} not advertised by codex probe")

        selection = {
            "profile_id": None,
            "configuration": {
                "agent_id": "codex",
                "model": model,
                "options": {"reasoning_effort": effort},
            },
        }
        _, prefs = http_json(port1, "GET", "/v1/agent-preferences", expect=200)
        http_json(
            port1,
            "PUT",
            "/v1/agent-preferences",
            body={
                "request_id": str(uuid.uuid4()),
                "expected_revision": prefs["revision"],
                "default_selection": selection,
                "pinned_agent_ids": [],
                "plan_selection": selection,
                "verify_selection": selection,
            },
            expect=200,
        )

        # 2. Register disposable Project and complete one Plan turn.
        _, project = http_json(port1, "POST", "/v1/projects", body={"path": str(repo_dir)}, expect=201)
        project_id = project["project_id"]

        origin_id = str(uuid.uuid4())
        checkpoint_marker = str(uuid.uuid4())
        proposal_input = {
            "brief": {
                "title": "Update status to v2",
                "objective": "Change status.txt from v1 to v2 and commit the change.",
                "constraints": ["Modify only status.txt", "Create exactly one Work Slice"],
                "acceptance_criteria": ["status.txt contains v2 followed by a newline", "Working tree is clean with one new commit"],
                "exploration_ids": [],
            },
            "projects": [{"project_id": project_id, "base_branch": "refs/heads/main"}],
            "leader_selection": selection,
        }
        http_json(
            port1, "POST", "/v1/plan/turns",
            body={"request_id": origin_id, "text": (
                f"Remember this marker for a future turn: {checkpoint_marker}. "
                "Call Sakti create_mission exactly once with these arguments, then confirm staging "
                "without approving it: " + json.dumps(proposal_input)
            )}, expect=202,
        )
        plan = poll(
            port1,
            "/v1/plan",
            lambda v: any(t["request_id"] == origin_id and t["status"] in ("completed", "failed") for t in v.get("turns", [])),
            120,
            "plan turn completion",
        )
        turn_row = next(t for t in plan["turns"] if t["request_id"] == origin_id)
        check(turn_row["status"] == "completed", f"plan turn failed: {turn_row.get('error_code')}")

        # 3. Require an MCP-staged proposal, then explicitly approve it.
        with closing(sqlite3.connect((data_dir / "host.sqlite3").as_uri() + "?mode=ro", uri=True)) as db:
            decision = db.execute(
                "SELECT proposal FROM toolkit_plan_decisions WHERE request_id=?", (origin_id,)
            ).fetchone()
            saved = db.execute(
                "SELECT checkpoint FROM plan_native_checkpoints WHERE request_id=?", (origin_id,)
            ).fetchone()
        check(decision is not None and json.loads(decision[0]) == proposal_input,
              "Plan did not stage the exact proposal over Sakti MCP")
        check(saved is not None, "Codex Plan did not save a native thread")
        native_thread = json.loads(saved[0])["session_id"]
        proposals = poll(port1, f"/v1/mission-proposals?origin_request_id={origin_id}",
                         lambda reply: len(reply.get("proposals", [])) == 1, 120, "Mission proposal")
        proposal = proposals["proposals"][0]
        _, approved = http_json(
            port1,
            "POST",
            f"/v1/mission-proposals/{proposal['proposal_id']}/approval",
            body={"revision": proposal["revision"], "leader_selection": selection},
            expect=(200, 201),
        )
        mid = approved["mission"]["mission_id"]

        mission = poll(
            port1,
            f"/v1/missions/{mid}",
            lambda m: m.get("leader_attempt", {}).get("status") in ("completed", "failed"),
            120,
            "specify leader attempt",
        )
        check(mission["leader_attempt"]["status"] == "completed", f"specify leader failed: {mission.get('leader_attempt')}")
        check(mission["phase"] == "specify", f"expected specify phase, got {mission.get('phase')}")

        # 4. Save & approve deterministic Specification, then approve Build.
        spec_body = {
            "request_id": str(uuid.uuid4()),
            "expected_revision": 0,
            "content": {
                "markdown": (
                    "# Status Update\n\nUpdate `status.txt` from `v1` to `v2` in a single Work Slice and commit the change.\n"
                    f"Independent Verify must call read_review_file for Project {project_id} at status.txt."
                ),
                "projects": [
                    {
                        "project_id": project_id,
                        "markdown": "Create exactly one Work Slice (`status-v2`). The Worker must overwrite `status.txt` so its exact content is `v2\\n`, stage `status.txt`, create one git commit with message `Update status to v2`, and leave `git status --porcelain` empty.\n",
                    }
                ],
            },
        }
        _, spec = http_json(port1, "PUT", f"/v1/missions/{mid}/specification", body=spec_body, expect=201)
        http_json(
            port1,
            "POST",
            f"/v1/missions/{mid}/specification/approval",
            body={"request_id": str(uuid.uuid4()), "revision": spec["revision"]},
            expect=200,
        )
        _, preview = http_json(port1, "GET", f"/v1/missions/{mid}/build-preview", expect=200)
        http_json(
            port1,
            "POST",
            f"/v1/missions/{mid}/build",
            body={
                "request_id": str(uuid.uuid4()),
                "specification_revision": spec["revision"],
                "projects": preview["projects"],
            },
            expect=202,
        )
        # 5. Wait for Work Slice graph, Worker execution, finish, and integration.
        graph = poll(
            port1,
            f"/v1/missions/{mid}/work-slices",
            lambda g: g.get("graph_state") in ("ready", "failed"),
            180,
            "work slice graph ready",
        )
        check(graph["graph_state"] == "ready", f"work slice graph failed: {graph.get('graph_state')}")
        slices = graph.get("slices", [])
        check(len(slices) == 1, f"expected 1 work slice, got {len(slices)}")
        slice_id = slices[0]["id"]

        chat = poll(
            port1,
            f"/v1/missions/{mid}/work-slices/{slice_id}/chat",
            lambda c: len(c.get("replies", [])) >= 1 and c["replies"][0].get("running") is False,
            240,
            "worker reply completion",
        )
        reply = chat["replies"][0]
        check(reply.get("error_code") is None, f"worker reply failed: {reply.get('error_code')}")
        attempt_id = chat["attempt_id"]
        if chat.get("chat_state") == "open":
            http_json(
                port1,
                "POST",
                f"/v1/missions/{mid}/work-slices/{slice_id}/chat/finish",
                body={"request_id": str(uuid.uuid4()), "attempt_id": attempt_id},
                expect=202,
            )

        integrations = poll(
            port1,
            f"/v1/missions/{mid}/worker-integrations",
            lambda v: any(e.get("state") in ("integrated", "failed") for e in v.get("integrations", [])),
            120,
            "worker integration",
        )
        entry = next(e for e in integrations["integrations"] if e.get("state") in ("integrated", "failed"))
        check(entry["state"] == "integrated", f"worker integration failed: {entry.get('error_code')}")
        worker_oid = entry["receipt"]["mission_commit"]

        # 6. Wait for Independent Verify (Codex) verdict.
        verify = poll(
            port1,
            f"/v1/missions/{mid}/verify",
            lambda v: v.get("state") in ("passed", "findings", "failed"),
            180,
            "independent verify completion",
        )
        check(verify["state"] == "passed", f"independent verify did not pass: state={verify.get('state')}")
        review_id = verify["review"]["review_id"]

        # 7. Wait for Merge awaiting_approval, explicitly approve, wait for Done.
        poll(
            port1,
            f"/v1/missions/{mid}/merge",
            lambda m: m.get("state") == "awaiting_approval",
            60,
            "merge awaiting_approval",
        )
        http_json(
            port1,
            "POST",
            f"/v1/missions/{mid}/merge",
            body={"request_id": str(uuid.uuid4()), "review_id": review_id},
            expect=202,
        )
        merge = poll(
            port1,
            f"/v1/missions/{mid}/merge",
            lambda m: m.get("state") in ("done", "needs_attention", "failed"),
            120,
            "merge completion",
        )
        check(merge["state"] == "done", f"merge failed: state={merge.get('state')}")
        merged_oid = merge["projects"][0]["merged_commit"]
        check((repo_dir / "status.txt").read_text(encoding="utf-8") == "v2\n", "status.txt mismatch after merge")

        # 8. Verify before restart with read-only codex_mission.py.
        before_msg = run_checker(checker, data_dir, repo_dir, port1, mid, worker_oid, merged_oid)

        # 9. Stop shipping Host cleanly, restart on same data root, re-verify.
        stop_host(proc, log_file)
        proc = None
        log_file = None

        proc, port2, log_file = start_host(host_bin, data_dir, tmp_root / "host2.ndjson")
        after_msg = run_checker(checker, data_dir, repo_dir, port2, mid, worker_oid, merged_oid)

        follow_up = str(uuid.uuid4())
        http_json(
            port2, "POST", "/v1/plan/turns",
            body={"request_id": follow_up, "text": "Reply with the exact marker from my prior Plan message."},
            expect=202,
        )
        plan = poll(
            port2, "/v1/plan",
            lambda v: any(t["request_id"] == follow_up and t["status"] in ("completed", "failed")
                          for t in v.get("turns", [])),
            180, "Plan continuation after restart",
        )
        resumed = next(t for t in plan["turns"] if t["request_id"] == follow_up)
        check(resumed["status"] == "completed" and checkpoint_marker in resumed["assistant_text"],
              f"Plan continuation failed: {resumed.get('error_code')}")

        # Read-only worker dispatch/reap + rollout tool family summary.
        with closing(sqlite3.connect((data_dir / "host.sqlite3").as_uri() + "?mode=ro", uri=True)) as con:
            resumed_checkpoint = con.execute(
                "SELECT checkpoint FROM plan_native_checkpoints WHERE request_id=?", (follow_up,)
            ).fetchone()
            row = con.execute(
                "SELECT dispatch, reaped, error_code FROM worker_runs LIMIT 1"
            ).fetchone()
        check(resumed_checkpoint is not None and json.loads(resumed_checkpoint[0])["session_id"] == native_thread,
              "Codex Plan opened a different native thread")
        tools = rollout_tool_summary(data_dir)
        stop_host(proc, log_file)
        proc = None
        log_file = None

        auth_sha_after = hashlib.sha256(auth_path.read_bytes()).hexdigest()
        check(auth_sha_before == auth_sha_after, "user auth.json was unexpectedly modified")

        summary = {
            "host_binary": "shipping_sakti_host",
            "codex_source": "installed",
            "codex_version": codex_version,
            "model": model,
            "effort": effort,
            "base_oid": base_oid,
            "worker_oid": worker_oid,
            "merged_oid": merged_oid,
            "worker_dispatch": row[0],
            "worker_reaped": bool(row[1]),
            "worker_error_code": row[2],
            "rollout_tools": tools,
            "before_restart": before_msg,
            "after_restart": after_msg,
            "plan_native_thread_resumed": True,
            "user_auth_unchanged": True,
        }
        print(json.dumps(summary, sort_keys=True))
    finally:
        if proc is not None and log_file is not None:
            stop_host(proc, log_file)
        if not keep:
            shutil.rmtree(tmp_root, ignore_errors=True)


if __name__ == "__main__":
    main()
