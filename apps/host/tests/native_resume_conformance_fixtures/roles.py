"""Opt-in role acceptance against the normal Host binary, never a test join."""
from contextlib import contextmanager
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from host import Blocked, Host, generation, provision, read_slot, require, wait
from matrix import Case, KNOWN
from seed import new_id, seed
from vibe_plan import checkpoint, turn


@contextmanager
def production(binary, case, *, worker=False):
    # Avoid ambient hooks/ACP overrides, user Git settings and unrelated logins.
    home = case.parent / "home"
    home.mkdir(exist_ok=True)
    env = {k: os.environ[k] for k in ("PATH", "LANG", "SSL_CERT_FILE", "SSL_CERT_DIR",
                                    "DBUS_SESSION_BUS_ADDRESS", "XDG_RUNTIME_DIR")
           if k in os.environ}
    env.update(HOME=str(home), SAKTI_HOST_DATA_DIR=str(case.data),
               SAKTI_HOST_ADDR="127.0.0.1:0", RUST_LOG="info")
    if case.profile:
        key = {"pi": "PI_CODING_AGENT_DIR", "mistral-vibe": "VIBE_HOME",
               "codex": "CODEX_HOME"}[case.agent]
        env[key] = str(case.profile)
    with tempfile.TemporaryFile(dir=home) as log:
        process = subprocess.Popen([binary], cwd=home, env=env, stdin=subprocess.DEVNULL,
                                   stdout=subprocess.DEVNULL, stderr=log)
        try:
            host = Host(case, process, log)
            wait(lambda: host.poll() and host.port, "host_start", 60)
            if worker:
                require("worker_containment_enabled" in host.events
                        and "worker_containment_fallback" not in host.events,
                        "systemd_scope_unavailable")
            yield host
        finally:
            if process.poll() is None:
                process.terminate()
                process.wait(timeout=45)


def role_update(host, role, selection, expected=200):
    preferences = host.request("agent-preferences")
    body = dict(request_id=new_id(), expected_revision=preferences["revision"],
                default_selection=preferences["default_selection"], pinned_agent_ids=[])
    body[role + "_selection"] = selection
    result = host.request("agent-preferences", body, expected, put=True)
    if expected == 200:
        require(result[role + "_selection"] == selection, "preference_mismatch")
    return result


def blocked_policy(host, agent, role):
    roles = host.request("agent-role-capabilities")["agents"]
    [row] = [row for row in roles if row["agent_id"] == agent]
    require(row[role] == "policy_unsupported", "unsupported_policy_exposed")
    choice = dict(configuration=dict(agent_id=agent, model=None, options={}), profile_id=None)
    before = host.request("agent-preferences")
    result = role_update(host, role, choice, 422)
    require(result["code"] == "unsupported_configuration", "wrong_policy_blocker")
    require(host.request("agent-preferences") == before, "policy_rejection_changed_preferences")
    require(not host.request("plan")["turns"]
            and not host.case.rows("SELECT 1 FROM verify_runs LIMIT 1")
            and not host.case.rows("SELECT 1 FROM worker_runs LIMIT 1"), "unexpected_prompt")


def plan(binary, case):
    marker = new_id()
    with production(binary, case) as host:
        if not (case.agent == "codex" and shutil.which("codex")):
            host.install()
        observed = host.request(f"agents/{case.agent}/probe", b"")
        require(observed["status"] == "ready", "probe_not_ready")
        config = dict(agent_id=case.agent, model=os.environ["SAKTI_ROLE_MODEL"], options={})
        if os.environ.get("SAKTI_ROLE_OPTION"):
            key, value = os.environ["SAKTI_ROLE_OPTION"].split("=", 1)
            config["options"][key] = value
        created = host.request("agent-profiles", dict(request_id=new_id(), name="Plan",
                                                       selection=config), 201)
        choice = dict(configuration=config, profile_id=created["profile_id"])
        role_update(host, "plan", choice)
        require(not host.request("projects")["projects"], "not_a_global_plan")
        first = turn(host, f"Remember {marker}. Reply only ACK without using tools.")
        require(first["status"] == "completed" and "ACK" in first["assistant_text"]
                and marker not in first["assistant_text"], "plan_initial")
        before = checkpoint(case.data) if case.agent in ("pi", "mistral-vibe") else None
        if before is not None:
            require(before["selection"] == choice and before.get("runtime"), "plan_binding")
    with production(binary, case) as host:
        follow = turn(host, "Reply with only the exact earlier marker. Do not use tools.")
        require(follow["status"] == "completed" and marker in follow["assistant_text"],
                "plan_followup")
        if before is not None:
            after = checkpoint(case.data)
            require(all(after[key] == before[key] for key in ("selection", "profile", "runtime",
                                                             "session_id")), "plan_resume_changed")
            if case.agent == "pi":
                require(after["history"].count("Remember " + marker) == 1, "history_duplicated")
        frozen = case.rows("SELECT selection_json FROM plan_answer_selections WHERE configured=1")
        require(len(frozen) == 2 and all(json.loads(row[0]) == choice for row in frozen),
                "plan_snapshot_changed")


def google_slot(case):
    # Before installing or seeding anything, check only the approved slot's
    # metadata. Provision reopens it with the same ownership/no-follow guards.
    try:
        read_slot(case, preflight=True)
    except FileNotFoundError:
        raise Blocked("antigravity_google_slot_missing") from None


def worker_blocker(agent, dispatch, error, events):
    # Never call a possible dispatch a preflight rejection. Use only the one
    # reaped operation in a private, single-turn root and closed Host event IDs.
    if agent == "antigravity" and dispatch == "not_dispatched":
        if error == "policy_unsupported":
            return "antigravity_policy_unsupported"
        if error == "unsupported_configuration":
            for code in ("antigravity_model_unavailable", "antigravity_thought_level_unavailable"):
                if code in events:
                    return code
    return error if error in KNOWN else "worker_failed"


def worker(binary, case):
    case.configure()
    if case.agent == "antigravity":
        google_slot(case)
    if case.agent == "codex":
        require(os.getenv("SAKTI_ROLE_CODEX_SOURCE") in ("installed", "managed"),
                "explicit_codex_source_required")
    with production(binary, case, worker=True) as host:
        if case.agent == "codex" and os.getenv("SAKTI_ROLE_CODEX_SOURCE") == "installed":
            host.inventory()  # no managed payload in this new root
        else:
            if case.agent == "codex":
                require(not shutil.which("codex"), "hide_installed_codex_for_managed_check")
            host.install()
    if case.profile:
        case.generation = generation(case.profile / case.profile_file)
    else:
        try:
            case.slot, case.generation = provision(case)
        except FileNotFoundError:
            raise Blocked("antigravity_google_slot_missing") from None
    case.pin = seed(case, case.config, entry_only=True)
    with production(binary, case, worker=True) as host:
        host.inventory()
        host.credential()
        case.check_authority()
        host.resume()

        def finished():
            require(host.process.poll() is None, "host_exited")
            rows = case.rows("SELECT operation_id,dispatch,reaped,error_code,output,process_group "
                             "FROM worker_runs")
            require(len(rows) <= 1, "duplicate_run")
            if not rows or not rows[0][2]:
                return False
            operation, dispatch, _, error, text, group = rows[0]
            if error:
                require(dispatch in ("not_dispatched", "unknown", "dispatched"), "bad_dispatch")
                case.evidence.update(dispatch=dispatch, reaped=True, output_present=bool(text))
                raise Blocked(worker_blocker(case.agent, dispatch, error, host.poll()))
            require(dispatch == "dispatched" and group and group > 1 and re.search(r"\bACK\b", text),
                    "missing_worker_ack")
            return operation

        operation = wait(finished, "no_worker_ack", 250)
        case.scope(operation, True)
        case.check_authority()
        require(len(host.request(case.chat)["replies"]) == 1, "worker_reply_count")
        if case.agent == "antigravity":
            require(not case.dispatches() and not case.boundaries(), "unexpected_native_enrollment")
        else:
            boundaries = case.boundaries()
            require(len(boundaries) == 1, "missing_native_boundary")
            op, _, _, origin, previous, attempt, adapter, oid, *_ = boundaries[0]
            require((op, attempt, adapter, oid) == (operation, case.aid, case.agent, case.pin[2])
                    and origin is None and previous is None, "unexpected_native_boundary")
        case.evidence.update(dispatch="dispatched", reaped=True,
                             native_boundary=case.agent != "antigravity")


def main(binary):
    os.umask(0o077)
    require(os.getenv("SAKTI_ROLE_LIVE") == "1", "explicit_opt_in_required")
    role, agent = os.getenv("SAKTI_ROLE"), os.getenv("SAKTI_ROLE_AGENT")
    require(role in ("plan", "worker", "verify"), "unknown_role")
    rows = json.loads((HERE / "matrix.json").read_bytes())
    [row] = [r for r in rows if r[:2] == [agent, "full_access"]]
    negative = role != "worker" and agent == "antigravity"
    require(negative or role != "verify", "use_live_independent_verify")
    profile = None
    if not negative and agent != "antigravity":
        name = {"mistral-vibe": "VIBE", "pi": "PI", "codex": "CODEX"}[agent]
        profile = Path(os.environ[f"SAKTI_NATIVE_CONFIGURED_{name}_DIR"]).resolve(strict=True)
    case = Case(row, "entry", profile)
    case.evidence = dict(agent=agent, role=role, acp_pin=row[2])
    if role == "worker" and agent == "codex":
        source = os.getenv("SAKTI_ROLE_CODEX_SOURCE")
        if source in ("installed", "managed"):
            case.evidence["source"] = source
    case.parent.mkdir(mode=0o700)
    try:
        if negative:
            with production(binary, case) as host:
                blocked_policy(host, agent, role)
        elif role == "plan":
            plan(binary, case)
        else:
            worker(binary, case)
    except Blocked as failure:
        case.evidence["blocker"] = str(failure)
    finally:
        # Only the normal locked Host may reconcile an owned scope. Keep
        # unresolved receipts; never attach a test-only cleanup process.
        receipts = case.data / "acp-scopes"
        unresolved = (any(not json.loads(p.read_bytes()).get("empty")
                          for p in receipts.glob("*.json"))
                      or any(not p.with_suffix(".json").is_file()
                             for p in receipts.glob("*.launch")))
        if unresolved:
            if hasattr(case, "slot") and generation(case.slot) == case.generation:
                case.slot.unlink()
            raise Blocked("private_root_retained_for_host_recovery")
        case.cleanup()
    if "blocker" in case.evidence:
        print(json.dumps(case.evidence))
        raise SystemExit(1)
    if negative:
        case.evidence.update(outcome="blocked_before_dispatch", blocker="policy_unsupported")
    else:
        case.evidence["outcome"] = "entry_confirmed"
    print(json.dumps(case.evidence))


if __name__ == "__main__":
    try:
        main(Path(sys.argv[1]).resolve(strict=True))
    except Blocked as failure:
        print(json.dumps(dict(blocker=str(failure))))
        raise SystemExit(1)
    except Exception:
        print(json.dumps(dict(blocker="role_fixture_or_local_setup")))
        raise SystemExit(1)
