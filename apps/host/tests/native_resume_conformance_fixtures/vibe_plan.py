"""Live unscoped Plan restart using managed Vibe and the user keyring."""

from contextlib import closing, contextmanager
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
from types import SimpleNamespace

sys.path.insert(0, str(Path(__file__).resolve().parent))
from host import Blocked, Host, require, wait
from seed import new_id


@contextmanager
def running(binary, case, root, *, signed_out=False):
    env = dict(
        os.environ,
        SAKTI_HOST_ADDR="127.0.0.1:0",
        SAKTI_HOST_DATA_DIR=str(case.data),
        RUST_LOG="info,sakti_host::harnesses::installation=debug",
    )
    env.pop("SAKTI_PLAN_PI_MODEL", None)
    env.pop("SAKTI_VIBE_ACP_BIN", None)
    if signed_out:
        home = root / "signed-out-home"
        home.mkdir()
        env.update(
            HOME=str(home),
            XDG_CONFIG_HOME=str(home / ".config"),
            PYTHON_KEYRING_BACKEND="keyring.backends.null.Keyring",
        )
        env.pop("MISTRAL_API_KEY", None)

    with tempfile.TemporaryFile() as log:
        process = subprocess.Popen(
            [binary],
            cwd=root,
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=log,
        )
        try:
            host = Host(case, process, log)
            wait(lambda: host.poll() and host.port, "host_start", 30)
            yield host
        except BaseException:
            for line in os.pread(log.fileno(), 1024 * 1024, 0).splitlines():
                try:
                    fields = json.loads(line).get("fields", {})
                except ValueError:
                    continue
                event = fields.get("event")
                if event in ("plan_turn_ended", "agent_install_preflight_failed"):
                    print("Host diagnostic:", event, fields.get("code"), flush=True)
            raise
        finally:
            if process.poll() is None:
                process.terminate()
                process.wait(timeout=30)


def turn(host, text):
    request_id = new_id()
    host.request("plan/turns", dict(request_id=request_id, text=text), 202)

    def terminal():
        return next(
            (
                turn
                for turn in host.request("plan")["turns"]
                if turn["request_id"] == request_id and turn["status"] != "running"
            ),
            False,
        )

    result = wait(terminal, "turn_timeout", 190)
    print("Plan turn:", result["status"], result.get("error_code"), flush=True)
    return result


def checkpoint(data):
    with closing(sqlite3.connect(f"file:{data}/host.sqlite3?mode=ro", uri=True)) as db:
        row = db.execute("SELECT checkpoint FROM plan_native_checkpoints").fetchone()
    require(row is not None, "no_native_checkpoint")
    return json.loads(row[0])


def replace_checkpoint(data, value):
    with closing(sqlite3.connect(data / "host.sqlite3")) as db, db:
        db.execute(
            "UPDATE plan_native_checkpoints SET checkpoint=?", (json.dumps(value),)
        )


def main(binary):
    with tempfile.TemporaryDirectory(prefix="sakti-vibe-plan-host-") as path:
        root = Path(path)
        case = SimpleNamespace(
            data=root / "data",
            agent="mistral-vibe",
            acp="3.2.1",
            mode="full_access",
            restricted=False,
        )
        marker = new_id()
        with running(binary, case, root) as host:
            try:
                host.install()
            except Blocked as error:
                if str(error) != "install_preflight_failed":
                    raise
                print("Retrying managed Vibe preflight once", flush=True)
                host.install()
            first = turn(host, f"Remember {marker}. Reply only ACK without using tools.")
            require(
                first["status"] == "completed" and marker not in first["assistant_text"],
                "initial_turn",
            )
            before = checkpoint(case.data)
            require(
                before["vibe_session"] and before["selection"]["configuration"]["model"],
                "missing_vibe_metadata",
            )

        with running(binary, case, root, signed_out=True) as host:
            blocked = turn(host, "What marker did I ask you to remember?")
            require(
                blocked.get("error_code") == "harness_auth_required"
                and not blocked["assistant_text"],
                "missing_profile_dispatched",
            )
            require(checkpoint(case.data) == before, "checkpoint_changed")

        other_account = {**before, "profile": "0" * 64}
        replace_checkpoint(case.data, other_account)
        with running(binary, case, root) as host:
            blocked = turn(host, "Repeat my marker with this mismatched identity.")
            require(
                blocked.get("error_code") == "harness_auth_required"
                and not blocked["assistant_text"],
                "different_account_dispatched",
            )
            require(checkpoint(case.data) == other_account, "checkpoint_changed")
        replace_checkpoint(case.data, before)

        with running(binary, case, root) as host:
            last = turn(host, "Return only the exact marker I asked you to remember.")
            require(
                last["status"] == "completed" and marker in last["assistant_text"],
                "resume_failed",
            )
            after = checkpoint(case.data)
            for field in ("session_id", "profile", "selection"):
                require(after[field] == before[field], f"{field}_changed")
            require(
                not any(
                    blocked_text in body
                    for body in after["vibe_session"]["files"].values()
                    for blocked_text in (
                        "What marker did I ask you to remember?",
                        "Repeat my marker with this mismatched identity.",
                    )
                ),
                "failed_turn_in_checkpoint",
            )
        print("Same Vibe session, account, and model across Host restart", flush=True)


if __name__ == "__main__":
    main(Path(sys.argv[1]).resolve(strict=True))
