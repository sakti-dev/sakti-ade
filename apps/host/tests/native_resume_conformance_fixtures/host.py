"""Only loopback Host HTTP, exact native settings slots and fixed subprocesses."""
import http.client
import json
import os
import re
import signal
import stat
import subprocess
import sys
import tempfile
import time
from contextlib import contextmanager
from pathlib import Path

from seed import new_id

ENTRY = "services::worker_production::conformance_host"
INSTALL_ERRORS = {"unavailable_toolchain", "prerequisite_missing", "invalid_manifest",
                  "download_failed", "checksum_mismatch", "unsafe_archive", "extraction_failed",
                  "preflight_failed", "interrupted", "store_unavailable"}


class Blocked(Exception):
    """Only closed, local labels can enter the evidence report."""


def require(value, code):
    if not value:
        raise Blocked(code)


def wait(predicate, code, seconds=45):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        result = predicate()
        if result:
            return result
        time.sleep(0.12)
    raise Blocked(code)


def slot_parts(agent, provider):
    if agent == "pi":
        require(provider in ("anthropic", "google", "mistral", "openai", "openrouter"),
                "pi_provider_not_supported")
        return "harnesses", agent, "worker-auth", provider + ".json"
    return "harnesses", agent, "worker-auth.json"


def generation(path):
    info = path.lstat()
    require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1 and info.st_uid == os.geteuid()
            and stat.S_IMODE(info.st_mode) == 0o600, "unsafe_worker_slot")
    return info.st_dev, info.st_ino, info.st_ctime_ns


def read_slot(case, preflight=False):
    # Read only this operator-selected *Worker Settings* slot. Never import
    # provider homes, logins, account DBs, an active installation or raw env keys.
    root = Path(os.environ.get("SAKTI_NATIVE_SETTINGS_ROOT", ""))
    require(root.is_absolute() and root.resolve(strict=True) == root, "settings_root_required")
    parts = slot_parts(case.agent, case.provider)
    directory = os.open(root, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        for part in (*parts[:-1], None):
            meta = os.fstat(directory)
            require(meta.st_uid == os.geteuid() and meta.st_mode & 0o022 == 0,
                    "unsafe_settings_directory")
            if part is not None:
                child = os.open(part, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW, dir_fd=directory)
                os.close(directory)
                directory = child
        fd = os.open(parts[-1], os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=directory)
    finally:
        os.close(directory)
    with os.fdopen(fd, "rb") as private:
        meta = os.fstat(fd)
        require(stat.S_ISREG(meta.st_mode) and meta.st_uid == os.geteuid() and meta.st_nlink == 1
                and stat.S_IMODE(meta.st_mode) in (0o400, 0o600)
                and 0 < meta.st_size <= 16384, "unsafe_settings_slot")
        if preflight:
            return
        payload = private.read(16385)
        require(len(payload) == meta.st_size and meta.st_ctime_ns == os.fstat(fd).st_ctime_ns,
                "settings_slot_changed")
        return payload


def provision(case):
    parts = slot_parts(case.agent, case.provider)
    payload = read_slot(case)
    # Host settings performs schema validation and authentication via /check.
    # Never put the secret in an HTTP request from the controller.
    path = case.data.joinpath(*parts)
    path.parent.mkdir(parents=True, exist_ok=True)
    require(path.parent.resolve(strict=True) == path.parent, "unsafe_slot_parent")
    with path.open("xb") as destination:
        destination.write(payload)
    return path, generation(path)


def antigravity_policy(entry):
    modes = [mode for mode in entry["modes"] if mode["mode"] == "full_access"]
    require(entry["blocker"] != "policy_unsupported" and len(modes) == 1
            and modes[0]["enforcement"] == "native_with_host_bridge"
            and modes[0]["restart_on_change"] is True
            and modes[0]["pending_action_resume"] == "no_pending_action",
            "antigravity_policy_unsupported")


class Host:
    def __init__(self, case, process, log):
        self.case, self.process, self.log = case, process, log
        self.port = None
        self.events = []
        self.provider_stages = []
        self.cursor = 0

    def poll(self):
        # No raw stderr, credentials, model output or identifiers leave this process.
        raw = os.pread(self.log.fileno(), 1024 * 1024, self.cursor)
        for line in raw.splitlines(keepends=True):
            if not line.endswith(b"\n"):
                break
            self.cursor += len(line)
            try:
                fields = json.loads(line)["fields"]
            except (ValueError, KeyError, TypeError):
                continue
            event = fields.get("event")
            if event == "host_started":
                match = re.fullmatch(r"127\.0\.0\.1:([0-9]+)", fields["address"])
                require(match and 0 < int(match[1]) < 65536, "non_loopback_host")
                self.port = int(match[1])
            if event == "worker_containment_enabled":
                require(fields["backend"] == "systemd", "systemd_unavailable")
            if event == "conformance_provider_rpc":
                self.provider_stages.append({key: fields[key] for key in ("stage", "method", "update", "key")
                                         if key in fields})
            self.events.append(event)
        return self.events

    def ready(self):
        events = self.poll()
        require("worker_containment_fallback" not in events, "systemd_scope_unavailable")
        require(self.process.poll() is None, "host_start_or_owned_scope_recovery_failed")
        return self.port and "worker_containment_enabled" in events and "conformance_armed" in events

    def request(self, path, body=None, status=200, *, put=False):
        require(self.process.poll() is None, "host_exited")
        # No redirects, hostnames, proxy discovery, or externally supplied URLs.
        connection = http.client.HTTPConnection("127.0.0.1", self.port, timeout=35)
        try:
            method = "PUT" if put else "GET" if body is None else "POST"
            connection.request(method, "/v1/" + path,
                               body if body is None or body == b"" else json.dumps(body),
                               {"Content-Type": "application/json", "X-Sakti-Settings": "1"})
            response = connection.getresponse()
            require(response.status == status, "host_http_" + str(response.status))
            require(response.getheader("cache-control") == "no-store", "missing_no_store")
            return json.loads(response.read(1024 * 1024))
        finally:
            connection.close()

    def credential(self):
        case = self.case
        if case.profile:
            if case.agent in ("mistral-vibe", "codex"):
                return  # The pinned provider process checks the account before dispatch.
            models = self.request("worker-runtime-capabilities/pi/models")
            require(any(item["model_id"] == case.config["model"] for item in models),
                    "configured_pi_model_unavailable")
            return
        rows = self.request("worker-credentials")["credentials"]
        [slot] = [s for s in rows if s["agent_id"] == case.agent and s["provider_id"] == case.provider]
        require(slot["storage"] == "managed", "worker_settings_slot_external")
        require(slot["configured"] is True, "antigravity_google_slot_missing"
                if case.agent == "antigravity" else "worker_slot_missing")
        result = self.request(f"worker-credentials/{case.agent}/{case.provider}/check", b"")
        if result["auth_status"] == "rejected":
            raise Blocked("worker_credential_rejected")
        require(result["auth_status"] == "verified", "worker_auth_check_unavailable")

    def install(self):
        case = self.case
        path = f"agents/{case.agent}/installation"
        request = dict(request_id=new_id(), expected_version=case.acp)
        self.request(path, request, 202)

        def complete():
            row = self.request(path)
            require(row["agent_id"] == case.agent and row["request_id"] == request["request_id"]
                    and row["requested_version"] == case.acp, "wrong_installation")
            if row["state"] == "installing":
                return False
            if row["error_code"] in INSTALL_ERRORS:
                raise Blocked("install_" + row["error_code"])
            require(row["state"] == "installed" and row["active_version"] == case.acp,
                    "managed_installation_not_ready")
            return True

        wait(complete, "install_timeout", 600)
        self.inventory()

    def inventory(self):
        case = self.case
        if not (case.agent == "codex" and case.profile):
            active = self.request(f"agents/{case.agent}/installation")
            require(active["active_version"] == case.acp and active["state"] == "installed",
                    "managed_pin_changed")
        rows = self.request("worker-runtime-capabilities")["providers"]
        [entry] = [s for s in rows if s["agent_id"] == case.agent]
        if case.agent == "antigravity":
            antigravity_policy(entry)
        require(entry["ready"] and not entry["blocker"], "pinned_native_runtime_unavailable")
        [mode] = [item for item in entry["modes"] if item["mode"] == case.mode]
        require(mode["restart_on_change"], "effective_policy_unavailable")
        if case.restricted:
            require(mode["enforcement"] == "host_bridge"
                    and mode["pending_action_resume"] == "requires_fresh_approval",
                    "pi_bridge_policy_unavailable")
        else:
            require(mode["pending_action_resume"] == "no_pending_action",
                    "full_access_policy_mismatch")

    def resume(self):
        route = f"missions/{self.case.mid}/resume-all"
        request = dict(request_id=new_id())
        require(self.request(route, request, 202) == request, "resume_all_not_accepted")
        require(self.request(route, request) == request, "resume_all_not_idempotent")

    def queue(self, text, expected=202):
        return self.request(self.case.chat + "/messages", dict(
            attempt_id=self.case.aid, request_id=new_id(), text=text), expected)


@contextmanager
def running(case, phase, marker=None, profile_override=None, path_prefix=None):
    home = case.data.parent / "home"
    home.mkdir(exist_ok=True)
    env = {name: os.environ[name] for name in ("PATH", "SSL_CERT_FILE", "SSL_CERT_DIR", "LANG")
           if name in os.environ}
    env.update(HOME=str(home), SAKTI_HOST_ADDR="127.0.0.1:0", SAKTI_HOST_DATA_DIR=str(case.data),
               SAKTI_NATIVE_CHILD="live-v1")
    if path_prefix:
        env["PATH"] = str(path_prefix) + os.pathsep + env["PATH"]
    if case.profile:
        variable = {"mistral-vibe": "VIBE_HOME", "codex": "CODEX_HOME", "pi": "PI_CODING_AGENT_DIR"}[case.agent]
        env[variable] = str(profile_override or case.profile)
        if case.agent == "mistral-vibe":
            env.update({key: os.environ[key] for key in ("DBUS_SESSION_BUS_ADDRESS", "XDG_RUNTIME_DIR")
                        if key in os.environ})
    control = dict(nonce=case.nonce, phase=phase, cut=case.cut, agent=case.agent, mode=case.mode,
                   attempt=case.aid, marker=marker,
                   vibe_keyring=bool(case.profile and case.agent == "mistral-vibe"),
                   codex_login=bool(case.profile and case.agent == "codex"))
    args = [os.environ["SAKTI_NATIVE_TEST_HOST"], "--exact", ENTRY, "--ignored",
            "--nocapture", "--test-threads=1"]
    with tempfile.TemporaryFile(dir=home) as log:
        process = subprocess.Popen(args, cwd=home, env=env, stdin=subprocess.PIPE,
                                   stdout=subprocess.DEVNULL, stderr=log)
        try:
            with process.stdin:
                process.stdin.write(json.dumps(control).encode())
            host = Host(case, process, log)
            wait(host.ready, "host_or_systemd_start_timeout", 90)
            yield host
        finally:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=45)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()
                    raise Blocked("host_shutdown_timeout")
                require(process.returncode == 0, "host_shutdown_failed")
            elif process.returncode != -signal.SIGKILL and not sys.exc_info()[0]:
                raise Blocked("host_exited")
