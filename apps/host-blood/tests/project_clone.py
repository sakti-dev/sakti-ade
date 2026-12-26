"""Exercise Project Clone over Iroh with a local Git fixture."""
import json
import os
import shutil
import sys
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from tempfile import TemporaryDirectory

from projects_parity import DB_FILE, RustHost, copy_store, envelope, iroh_host, make_checkout


def run(host, probe, library, root):
    baseline = root / "baseline"
    with RustHost(host, baseline):
        pass
    database = copy_store(baseline, root / "blood") / DB_FILE
    home = root / "home"
    home.mkdir()
    source = make_checkout(home, root / "source", "cloned fixture")
    real_git = shutil.which("git")
    assert real_git
    binaries = root / "bin"
    binaries.mkdir()
    git = binaries / "git"
    gate = root / "cloning"
    release = root / "release"
    git.write_text(f"""#!{sys.executable}
import os, sys, time
from pathlib import Path
args = sys.argv[1:]
if args[:3] != ['-c', 'core.hooksPath=/dev/null', 'clone']:
    os.execv({real_git!r}, [{real_git!r}, *args])
assert args[3:5] == ['--no-recurse-submodules', '--'], args
assert os.environ['GIT_ALLOW_PROTOCOL'] == 'https:ssh'
assert os.environ['GIT_TERMINAL_PROMPT'] == '0'
url, target = args[5:]
if url.endswith('/fail.git'):
    Path(target, 'partial').write_text('keep fixture output')
    sys.exit(1)
Path({str(gate)!r}).touch()
deadline = time.monotonic() + 10
while not Path({str(release)!r}).exists():
    assert time.monotonic() < deadline
    time.sleep(0.025)
os.environ['GIT_ALLOW_PROTOCOL'] = 'file'
os.execv({real_git!r}, [{real_git!r}, 'clone', '--local', '--', {str(source)!r}, target])
""")
    git.chmod(0o700)
    destination = root / "checkouts"
    destination.mkdir()
    env = {"PATH": str(binaries) + os.pathsep + os.environ["PATH"]}
    route = "/v1/projects/clone"

    def request(call, method, path, body=None):
        return call(json.dumps(envelope(method, path, body)).encode())

    def clone(call, url):
        return request(call, "POST", route, {"url": url, "destination": str(destination)})

    with iroh_host(probe, library, database, plan_env=env) as (call, _):
        assert clone(call, "file:///local.git") == {
            "status": 400, "body": {"code": "invalid_request"},
        }
        with ThreadPoolExecutor(max_workers=1) as pool:
            pending = pool.submit(clone, call, "https://fixture.invalid/repository.git")
            try:
                deadline = time.monotonic() + 5
                while not gate.exists():
                    assert not pending.done(), pending.result()
                    assert time.monotonic() < deadline, "clone did not reach fixture"
                    time.sleep(0.025)
                assert call(b"health") == {"protocol_version": 1, "status": "ok"}
            finally:
                release.touch()
            result = pending.result(timeout=10)
        assert result["status"] == 201, result
        project = result["body"]
        checkout = destination / "repository"
        assert project["root_path"] == str(checkout), project
        assert (checkout / "README.md").read_text().strip() == "cloned fixture"
        assert clone(call, "https://fixture.invalid/repository.git") == {
            "status": 409, "body": {"code": "destination_exists"},
        }
        assert clone(call, "https://fixture.invalid/fail.git") == {
            "status": 502, "body": {"code": "clone_failed"},
        }
        assert (destination / "fail" / "partial").read_text() == "keep fixture output"
    with iroh_host(probe, library, database) as (call, _):
        result = request(call, "GET", "/v1/projects")
        assert result == {"status": 200, "body": {"projects": [project]}}, result
    print("Project Clone Iroh passed: live health, registration, collision, partial output, and restart")


if __name__ == "__main__":
    if len(sys.argv) != 4:
        raise SystemExit("usage: project_clone.py HOST_BINARY PROBE_BINARY LIBHOST_BLOOD_SO")
    binaries = (Path(value).resolve() for value in sys.argv[1:])
    with TemporaryDirectory(prefix="sakti-project-clone-") as directory:
        run(*binaries, Path(directory))
