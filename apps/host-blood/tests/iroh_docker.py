"""Exercise Iroh direct and HTTPS relay-only with separate Docker containers."""

import json
import os
import selectors
import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory
from uuid import uuid4

from iroh_cross_machine import fixture_events


def run(probe, library, relay_fixture, root):
    prefix = f"sakti-iroh-{uuid4().hex[:10]}"
    image = f"{prefix}:fixture"
    containers = []
    networks = []
    artifacts = root / "inputs"
    artifacts.mkdir()
    for name, source in {
        "probe": probe, "host.so": library, "relay": relay_fixture,
        "client.py": Path(__file__).with_name("iroh_cross_machine.py"),
    }.items():
        (artifacts / name).write_bytes(source.read_bytes())
        (artifacts / name).chmod(0o755)
    host_data = root / "host"
    client_data = root / "client"
    public = root / "public"
    for directory in (host_data, client_data, public):
        directory.mkdir(mode=0o700)
    (host_data / "activity.json").write_text(json.dumps(fixture_events()))
    (root / "empty").mkdir()

    def docker(*args, capture=False):
        result = subprocess.run(["docker", *args], text=True, capture_output=capture, timeout=60)
        if result.returncode:
            raise RuntimeError(f"Docker {args[0]} failed: {result.stdout or ''} {result.stderr or ''}")
        return result

    def container(name, network, command, mounts, *, env=None, detached=False, extra_network=None):
        name = f"{prefix}-{name}"
        args = [
            "--name", name, "--network", network, "--cap-drop", "ALL",
            "--security-opt", "no-new-privileges", "--user", f"{os.getuid()}:{os.getgid()}",
            "--tmpfs", "/tmp:rw,nosuid,nodev,mode=1777",
            "--mount", "type=bind,src=/nix/store,dst=/nix/store,readonly",
            "--mount", f"type=bind,src={artifacts},dst=/inputs,readonly",
        ]
        for local, target, readonly in mounts:
            suffix = ",readonly" if readonly else ""
            args.extend(["--mount", f"type=bind,src={local},dst={target}{suffix}"])
        for key, value in (env or {}).items():
            args.extend(["--env", f"{key}={value}"])
        containers.append(name)
        docker("create", *args, image, *command, capture=True)
        if extra_network:
            docker("network", "connect", "--alias", "relay", extra_network, name)
        if detached:
            docker("start", name, capture=True)
            return name
        return docker("start", "--attach", name, capture=True).stdout

    def startup(name, event):
        with subprocess.Popen(
            ["docker", "logs", "--follow", name],
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        ) as logs:
            try:
                with selectors.DefaultSelector() as selector:
                    selector.register(logs.stdout, selectors.EVENT_READ)
                    assert selector.select(timeout=30), f"{name} never emitted {event}"
                value = json.loads(logs.stdout.readline())
                assert value["event"] == event, value
                return value
            finally:
                logs.terminate()
                logs.wait(timeout=10)

    try:
        archive = subprocess.check_output(["tar", "-C", root / "empty", "-cf", "-", "."])
        subprocess.run(["docker", "import", "-", image], input=archive, stdout=subprocess.DEVNULL,
                       check=True, timeout=30)
        for suffix in ("host", "client"):
            network = f"{prefix}-{suffix}"
            docker("network", "create", "--internal", network, capture=True)
            networks.append(network)
        host_net, client_net = networks
        allowed = container("identity", host_net, ["/inputs/probe", "--peer-id", "/client/allowed"],
                            [(client_data, "/client", False)]).strip()
        host_env = {
            "SAKTI_BLOOD_IROH_ALLOWLIST": allowed,
            "SAKTI_BLOOD_CHAT_FIXTURE": "/host/activity.json",
        }
        for mode in ("direct", "https"):
            env = host_env.copy()
            client_x = []
            network = host_net
            if mode == "https":
                # Host and client no longer share a network. The HTTPS relay
                # is the only container attached to both, and both peers
                # explicitly disable their direct Iroh transports.
                relay = container(
                    "relay", host_net,
                    ["/inputs/relay", "--tls", "--bind", "0.0.0.0:4433", "--san",
                     f"{prefix}-relay", "--trust-root-out", "/public/relay.der"],
                    [(public, "/public", False)], detached=True, extra_network=client_net,
                )
                startup(relay, "relay_started")
                env.update(
                    SAKTI_BLOOD_IROH_MODE="relay-only",
                    SAKTI_BLOOD_IROH_RELAY=f"https://{prefix}-relay:4433/",
                    SAKTI_BLOOD_IROH_TRUST_ROOT="/public/relay.der",
                )
                network = client_net
                client_x.extend(["--trust-root", "/public/relay.der"])
            else:
                env.update(SAKTI_BLOOD_IROH_MODE="remote", SAKTI_BLOOD_IROH_BIND="0.0.0.0:0")

            host = container(
                f"host-{mode}", host_net, ["/inputs/probe", "/inputs/host.so", "--serve"],
                [(host_data, "/host", True), (public, "/public", True)],
                env=env, detached=True,
            )
            metadata = startup(host, "host_started")
            if mode == "direct":
                address = docker("inspect", "--format",
                                 f'{{{{(index .NetworkSettings.Networks "{host_net}").IPAddress}}}}',
                                 host, capture=True).stdout.strip()
                port = metadata["address"].rsplit(":", 1)[1]
                client_x.extend(["--direct-address", f"{address}:{port}"])
            (public / "startup.json").write_text(json.dumps(metadata))
            output = container(
                f"client-{mode}", network,
                [sys.executable, "/inputs/client.py", "/inputs/probe", "--server-startup",
                 "/public/startup.json", "--allowed-dir", "/client/allowed", *client_x],
                [(client_data, "/client", False), (public, "/public", True)],
            )
            print(output.strip(), flush=True)
            docker("stop", "--time", "5", host, capture=True)
            exit_code = docker("inspect", "--format", "{{.State.ExitCode}}", host, capture=True)
            assert exit_code.stdout.strip() == "0", exit_code.stdout
    finally:
        for name in reversed(containers):
            subprocess.run(["docker", "rm", "--force", name], capture_output=True, timeout=15)
        for network in reversed(networks):
            subprocess.run(["docker", "network", "rm", network], capture_output=True, timeout=15)
        subprocess.run(["docker", "image", "rm", image], capture_output=True, timeout=15)


if __name__ == "__main__":
    if len(sys.argv) != 4:
        raise SystemExit("usage: iroh_docker.py PROBE_BINARY LIBHOST_BLOOD_SO RELAY_FIXTURE")
    with TemporaryDirectory(prefix="sakti-docker-iroh-") as directory:
        run(*(Path(value).resolve() for value in sys.argv[1:]), Path(directory))
