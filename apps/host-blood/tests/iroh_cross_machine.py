"""Cross-machine Iroh admission and cursor replay over direct or HTTPS relay.

This helper runs separate Host and client processes. Addresses may come from a
local fixture, an externally supplied direct socket, or an externally supplied
HTTP/HTTPS relay URL. Host and client processes can be placed in separate Linux
network namespaces with ``--host-netns-pid`` and ``--client-netns-pid``; that is
local namespace isolation, not two physical machines.
"""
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


def in_namespace(pid, command):
    if pid is None:
        return command
    return ["nsenter", "--target", str(pid), "--net", "--", *command]


def relay_fixture_command(fixture, args, trust_root):
    command = [str(fixture), "--bind", args.relay_bind]
    if args.relay_tls:
        command.append("--tls")
        command.extend(["--trust-root-out", str(trust_root)])
        for san in args.relay_san:
            command.extend(["--san", san])
    return command


def fixture_events():
    return [{
        "seq": seq, "scope": "plan", "id": "captain", "turn_id": "fixture",
        "ts_ms": seq, "event": {"type": "text_delta", "delta": str(seq)},
    } for seq in (1, 2)]


def check_client(probe, target, env, allowed_dir, unknown_dir, client_netns_pid):
    def client(flag, directory, request):
        command = in_namespace(
            client_netns_pid, [str(probe), flag, *target]
        )
        return subprocess.run(
            command,
            env={**env, "SAKTI_BLOOD_IROH_CLIENT_DIR": str(directory)},
            input=request, text=True, capture_output=True, timeout=10,
        )

    health = client("--connect", allowed_dir, "health")
    assert health.returncode == 0, health.stderr
    assert json.loads(health.stdout) == {"protocol_version": 1, "status": "ok"}
    subscription = json.dumps({
        "type": "subscribe", "scope": "plan", "id": "captain", "after_seq": 99,
    })
    activity = client("--subscribe", allowed_dir, subscription)
    assert activity.returncode == 0, activity.stderr
    assert json.loads(activity.stdout)["event"]["type"] == "resync_required"
    for flag, payload in (("--connect", "health"), ("--subscribe", subscription)):
        denied = client(flag, unknown_dir, payload)
        assert denied.returncode != 0 and not denied.stdout, denied
        assert "peer not admitted" in denied.stderr, denied
    assert client("--connect", allowed_dir, "health").returncode == 0

    def read_one(cursor):
        request = json.dumps({
            "type": "subscribe", "scope": "plan", "id": "captain", "after_seq": cursor,
        })
        command = in_namespace(
            client_netns_pid, [str(probe), "--subscribe", *target]
        )
        with subprocess.Popen(
            command,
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
    assert applied == fixture_events()[0], applied
    # Reconnect with the last applied cursor; the next event must follow.
    assert read_one(applied["seq"]) == fixture_events()[1]


def run(probe, library, root, args):
    env = {
        key: value
        for key, value in os.environ.items()
        if not key.startswith("SAKTI_BLOOD_")
    }
    allowed_dir = root / "allowed"
    unknown_dir = root / "unknown"
    allowed = subprocess.check_output([probe, "--peer-id", allowed_dir], env=env, text=True).strip()
    fixture = root / "activity.json"
    fixture.write_text(json.dumps(fixture_events()))
    env.update(
        SAKTI_BLOOD_IROH_ALLOWLIST=allowed,
        SAKTI_BLOOD_CHAT_FIXTURE=str(fixture),
    )

    use_relay = args.relay_fixture is not None or args.relay_url is not None
    if use_relay and args.direct_address is not None:
        raise SystemExit("--direct-address cannot be combined with a relay")
    if args.relay_fixture is not None and args.relay_url is not None:
        raise SystemExit("--relay-fixture and --relay-url are mutually exclusive")

    trust_root = None
    if args.trust_root is not None:
        trust_root = args.trust_root.resolve()
        assert trust_root.is_file(), f"missing trust root {trust_root}"
    if args.relay_fixture is not None and args.relay_tls:
        trust_root = (
            trust_root
            if trust_root is not None
            else root / "relay-trust-root.der"
        )

    def start_relay():
        if args.relay_fixture is None:
            return nullcontext(None)
        command = relay_fixture_command(args.relay_fixture, args, trust_root)
        return started_process(command, env, "relay_started")

    relay = start_relay() if args.relay_fixture is not None else nullcontext(None)
    with relay as relay_info:
        if use_relay:
            relay_url = args.relay_url
            if relay_info is not None:
                relay_url = relay_info["relay_url"]
                if args.relay_tls:
                    assert relay_info.get("trust_root") == str(trust_root), relay_info
                    assert relay_url.startswith("https://"), relay_info
            env.update(
                SAKTI_BLOOD_IROH_MODE="relay-only",
                SAKTI_BLOOD_IROH_RELAY=relay_url,
                SAKTI_BLOOD_IROH_CLIENT_RELAY=relay_url,
            )
            mode = "HTTPS" if relay_url.startswith("https://") else "HTTP"
        else:
            env.update(SAKTI_BLOOD_IROH_MODE="remote", SAKTI_BLOOD_IROH_BIND=args.host_bind)
            mode = "Direct"
        if trust_root is not None:
            env["SAKTI_BLOOD_IROH_TRUST_ROOT"] = str(trust_root)

        host_command = in_namespace(
            args.host_netns_pid, [str(probe), str(library), "--serve"]
        )
        with started_process(host_command, env, "host_started") as startup:
            target = [startup["endpoint_id"]]
            if use_relay:
                assert startup.get("relay_url") == relay_url and "address" not in startup, startup
            else:
                if args.direct_address is not None:
                    target.append(args.direct_address)
                else:
                    target.append(startup["address"])

            check_client(probe, target, env, allowed_dir, unknown_dir, args.client_netns_pid)
    scope = []
    if args.host_netns_pid is not None or args.client_netns_pid is not None:
        scope.append("network-namespace isolation")
    print(f"{mode} Iroh peer admission and cursor replay passed"
          + (f" ({', '.join(scope)})" if scope else ""))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("probe", type=Path)
    parser.add_argument("library", type=Path, nargs="?")
    parser.add_argument("--server-startup", type=Path, help="host_started JSON from an already running Host")
    parser.add_argument("--allowed-dir", type=Path, help="client identity directory whose ID is allowlisted")
    parser.add_argument("--write-fixture", type=Path, help="write the matching activity journal for a test Host")
    parser.add_argument("--host-bind", default="127.0.0.1:0")
    parser.add_argument("--host-netns-pid", type=int)
    parser.add_argument("--client-netns-pid", type=int)
    parser.add_argument("--direct-address", help="externally supplied Host socket address")
    parser.add_argument("--relay-url", help="externally supplied HTTP or HTTPS relay URL")
    parser.add_argument("--relay-fixture", type=Path)
    parser.add_argument("--relay-tls", action="store_true")
    parser.add_argument("--relay-bind", default="127.0.0.1:0")
    parser.add_argument("--relay-san", action="append", default=[])
    parser.add_argument("--trust-root", type=Path, help="DER trust root for an HTTPS relay")
    args = parser.parse_args()
    if args.write_fixture:
        with args.write_fixture.open("x") as handle:
            json.dump(fixture_events(), handle)
        raise SystemExit(0)
    if args.server_startup:
        if args.allowed_dir is None or not args.allowed_dir.is_dir():
            parser.error("--server-startup requires an existing --allowed-dir")
        if args.library or args.relay_fixture or args.host_netns_pid is not None:
            parser.error("--server-startup uses an existing Host process")
        startup = json.loads(args.server_startup.read_text())
        assert startup["event"] == "host_started", startup
        target = [startup["endpoint_id"]]
        env = {key: value for key, value in os.environ.items()
               if not key.startswith("SAKTI_BLOOD_")}
        relay_url = args.relay_url or startup.get("relay_url")
        if relay_url:
            if "address" in startup or args.direct_address:
                parser.error("relay-only verification requires a relay-only Host")
            if not relay_url.startswith("https://"):
                parser.error("remote relay verification requires an HTTPS URL")
            env["SAKTI_BLOOD_IROH_CLIENT_RELAY"] = relay_url
        else:
            target.append(args.direct_address or startup["address"])
        if args.trust_root:
            env["SAKTI_BLOOD_IROH_TRUST_ROOT"] = str(args.trust_root.resolve(strict=True))
        with TemporaryDirectory(prefix="sakti-iroh-unlisted-peer-") as directory:
            check_client(args.probe.resolve(), target, env, args.allowed_dir.resolve(),
                         Path(directory) / "unknown", args.client_netns_pid)
        mode = "HTTPS relay-only" if relay_url else "Direct"
        print(f"{mode} Iroh admission and replay passed against the supplied Host")
        raise SystemExit(0)
    if args.library is None:
        parser.error("local fixture mode requires the Blood library path")
    if args.relay_tls and args.relay_fixture is None:
        parser.error("--relay-tls applies only to --relay-fixture")
    with TemporaryDirectory(prefix="sakti-iroh-cross-") as directory:
        run(
            args.probe.resolve(),
            args.library.resolve(),
            Path(directory),
            argparse.Namespace(
                **{
                    **vars(args),
                    "relay_fixture": args.relay_fixture.resolve() if args.relay_fixture else None,
                }
            ),
        )
