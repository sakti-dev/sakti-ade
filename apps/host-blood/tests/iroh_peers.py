"""Check standalone Iroh admission with separate client processes."""
import argparse
import json
import os
import selectors
import subprocess
from contextlib import contextmanager, nullcontext
from pathlib import Path
from tempfile import TemporaryDirectory


@contextmanager
def started_process(command, env, expected_event):
    with subprocess.Popen(command, env=env, stdout=subprocess.PIPE, text=True) as process:
        try:
            with selectors.DefaultSelector() as selector:
                selector.register(process.stdout, selectors.EVENT_READ)
                assert selector.select(timeout=10), f"Process did not emit {expected_event}"
            startup = json.loads(process.stdout.readline())
            assert startup["event"] == expected_event, startup
            yield startup
        finally:
            process.terminate()
            try:
                process.wait(timeout=10)
            except subprocess.TimeoutExpired:
                process.kill()
                raise
    assert process.returncode == 0, process.returncode


def run(probe, library, root, *, host_bind="127.0.0.1:0", host_netns_pid=None, relay_fixture=None):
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
        SAKTI_BLOOD_IROH_ALLOWLIST=allowed,
        SAKTI_BLOOD_CHAT_FIXTURE=str(fixture),
    )
    subscription = json.dumps({
        "type": "subscribe", "scope": "plan", "id": "captain", "after_seq": 1,
    })
    command = [probe, library, "--serve"]
    if host_netns_pid is not None:
        command = ["nsenter", "--target", str(host_netns_pid), "--net", "--", *command]
    relay = started_process([relay_fixture], env, "relay_started") if relay_fixture else nullcontext(None)
    with relay as relay_info:
        if relay_info:
            relay_url = relay_info["relay_url"]
            env.update(SAKTI_BLOOD_IROH_MODE="relay-only", SAKTI_BLOOD_IROH_RELAY=relay_url,
                       SAKTI_BLOOD_IROH_CLIENT_RELAY=relay_url)
        else:
            env.update(SAKTI_BLOOD_IROH_MODE="remote", SAKTI_BLOOD_IROH_BIND=host_bind)
        with started_process(command, env, "host_started") as startup:
            target = [startup["endpoint_id"]]
            if relay_info:
                assert startup["relay_url"] == relay_url and "address" not in startup, startup
            else:
                target.append(startup["address"])

            def client(flag, directory, request):
                return subprocess.run(
                    [probe, flag, *target],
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

            events = [{
                "seq": seq, "scope": "plan", "id": "captain", "turn_id": "fixture",
                "ts_ms": seq, "event": {"type": "text_delta", "delta": str(seq)},
            } for seq in (1, 2)]
            fixture.write_text(json.dumps(events))

            def read_one(cursor):
                request = json.dumps({
                    "type": "subscribe", "scope": "plan", "id": "captain", "after_seq": cursor,
                })
                with subprocess.Popen(
                    [probe, "--subscribe", *target],
                    env={**env, "SAKTI_BLOOD_IROH_CLIENT_DIR": str(allowed_dir)},
                    stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
                ) as subscriber:
                    try:
                        subscriber.stdin.write(request)
                        subscriber.stdin.close()
                        with selectors.DefaultSelector() as selector:
                            selector.register(subscriber.stdout, selectors.EVENT_READ)
                            assert selector.select(timeout=10), "No activity after subscribing"
                        return json.loads(subscriber.stdout.readline())
                    finally:
                        subscriber.terminate()
                        subscriber.wait(timeout=10)

            applied = read_one(0)
            assert applied == events[0], applied
            assert read_one(applied["seq"]) == events[1]
    mode = "Relay-only" if relay_fixture else "Direct"
    print(f"{mode} Iroh peer admission and subscription cursor replay passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("probe", type=Path)
    parser.add_argument("library", type=Path)
    parser.add_argument("--host-bind", default="127.0.0.1:0")
    parser.add_argument("--host-netns-pid", type=int)
    parser.add_argument("--relay-fixture", type=Path)
    args = parser.parse_args()
    if args.relay_fixture and args.host_netns_pid is not None:
        parser.error("the local relay fixture runs in the same namespace as the Host")
    with TemporaryDirectory(prefix="sakti-iroh-peers-") as directory:
        run(args.probe.resolve(), args.library.resolve(), Path(directory),
            host_bind=args.host_bind, host_netns_pid=args.host_netns_pid,
            relay_fixture=args.relay_fixture.resolve() if args.relay_fixture else None)
