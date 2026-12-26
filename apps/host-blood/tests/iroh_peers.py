"""Check standalone Iroh admission with separate client processes."""
import json
import os
import selectors
import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory


def run(probe, library, root):
    env = {
        key: value
        for key, value in os.environ.items()
        if not key.startswith("SAKTI_BLOOD_")
    }
    allowed_dir = root / "allowed"
    unknown_dir = root / "unknown"
    allowed = subprocess.check_output([probe, "--peer-id", allowed_dir], env=env, text=True).strip()
    fixture = root / "activity.json"
    fixture.write_text("[]")
    env.update(
        SAKTI_BLOOD_IROH_MODE="remote",
        SAKTI_BLOOD_IROH_BIND="127.0.0.1:0",
        SAKTI_BLOOD_IROH_ALLOWLIST=allowed,
        SAKTI_BLOOD_CHAT_FIXTURE=str(fixture),
    )
    subscription = json.dumps({
        "type": "subscribe", "scope": "plan", "id": "captain", "after_seq": 1,
    })
    with subprocess.Popen([probe, library, "--serve"], env=env, stdout=subprocess.PIPE, text=True) as host:
        try:
            with selectors.DefaultSelector() as selector:
                selector.register(host.stdout, selectors.EVENT_READ)
                assert selector.select(timeout=10), "Iroh Host did not start"
            startup = json.loads(host.stdout.readline())
            assert startup["event"] == "host_started", startup

            def client(flag, directory, request):
                return subprocess.run(
                    [probe, flag, startup["endpoint_id"], startup["address"]],
                    env={**env, "SAKTI_BLOOD_IROH_CLIENT_DIR": str(directory)},
                    input=request, text=True, capture_output=True, timeout=10,
                )

            health = client("--connect", allowed_dir, "health")
            assert health.returncode == 0, health.stderr
            assert json.loads(health.stdout) == {"protocol_version": 1, "status": "ok"}
            activity = client("--subscribe", allowed_dir, subscription)
            assert activity.returncode == 0, activity.stderr
            assert json.loads(activity.stdout)["event"]["type"] == "resync_required"
            for flag, payload in (("--connect", "health"), ("--subscribe", subscription)):
                denied = client(flag, unknown_dir, payload)
                assert denied.returncode != 0 and not denied.stdout, denied
            assert client("--connect", allowed_dir, "health").returncode == 0
        finally:
            host.terminate()
            try:
                host.wait(timeout=10)
            except subprocess.TimeoutExpired:
                host.kill()
                raise
    assert host.returncode == 0, host.returncode
    print("Iroh peer admission passed on request and subscription ALPNs")


if __name__ == "__main__":
    if len(sys.argv) != 3:
        raise SystemExit("usage: iroh_peers.py PROBE_BINARY LIBHOST_BLOOD_SO")
    binaries = (Path(arg).resolve() for arg in sys.argv[1:])
    with TemporaryDirectory(prefix="sakti-iroh-peers-") as directory:
        run(*binaries, Path(directory))
