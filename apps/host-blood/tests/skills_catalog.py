"""Exercise the Skills Catalog and its cache through Iroh with disposable commands."""

import json
import os
import sys
from pathlib import Path
from tempfile import TemporaryDirectory

from projects_parity import DB_FILE, RustHost, copy_store, envelope, iroh_host


def run(host, probe, library, root):
    with RustHost(host, root / "baseline"):
        pass
    database = copy_store(root / "baseline", root / "blood") / DB_FILE
    binaries = root / "bin"
    binaries.mkdir()
    curl = binaries / "curl"
    curl.write_text(f"#!{sys.executable}\n" + r'''
import json, sys
from pathlib import Path

root = Path(__file__).parent
args = sys.argv[1:]
token = "sakti_install_" + "X" * 43
assert args[0] == "--disable" and "--location" not in args
assert not any(token in arg for arg in args)
assert args[args.index("--proto") + 1] == "=https"
method = args[args.index("--request") + 1]
url = args[args.index("--url") + 1]
assert url.startswith("https://sakti-skills-api.vercel.app/v1/")
headers = sys.stdin.read()
with (root / "requests").open("a") as requests:
    requests.write(f"{method} {url.split('/v1/', 1)[1]}\n")
if method == "POST":
    assert not headers and url.endswith("/installations")
    status, retry, body = 201, "", {"token": token}
else:
    assert headers == f"Authorization: Bearer {token}\n"
    if "q=limited" in url:
        status, retry, body = 429, "9", {}
    elif "q=expired" in url:
        status, retry, body = 401, "", {}
    else:
        status, retry, body = 200, "", {"items": ["fixture"]}
sys.stdout.write(f"{json.dumps(body)}\n{status}\n{retry}\n.")
''')
    curl.chmod(0o700)
    secrets = binaries / "secret-tool"
    secrets.write_text(f"#!{sys.executable}\n" + r'''
import sys
from pathlib import Path

store = Path(__file__).with_name("installation")
match sys.argv[1]:
    case "lookup":
        if not store.exists(): raise SystemExit(1)
        print(store.read_text())
    case "store":
        store.write_text(sys.stdin.read())
    case "clear":
        store.unlink(missing_ok=True)
''')
    secrets.chmod(0o700)
    env = {"PATH": str(binaries) + os.pathsep + os.environ["PATH"]}
    catalog = "/v1/skills/catalog"

    def request(call, suffix, status):
        reply = call(json.dumps(envelope("GET", catalog + suffix)).encode())
        assert reply["status"] == status, reply
        return reply["body"]

    with iroh_host(probe, library, database, plan_env=env) as (call, _):
        request(call, "?page=2&q=bad", 400)
        assert not (binaries / "requests").exists()
        assert request(call, "?q=sample", 200) == {"items": ["fixture"]}
        assert request(call, "/sources/fixture/sample", 200) == {"items": ["fixture"]}
        assert request(call, "?q=limited", 429) == {"code": "catalog_rate_limited", "retryAfterSeconds": 9}
    with iroh_host(probe, library, database, plan_env=env) as (call, _):
        assert request(call, "/sources", 200) == {"items": ["fixture"]}
        requests = (binaries / "requests").read_text().splitlines()
        assert requests.count("POST installations") == 1, requests
        assert request(call, "?q=expired", 503) == {"code": "catalog_unavailable"}
        assert not (binaries / "installation").exists()
        assert request(call, "?q=sample", 200) == {"items": ["fixture"]}
        assert (binaries / "requests").read_text().splitlines().count("POST installations") == 2
    print("Skills Catalog Iroh passed: route validation, enrollment, rate limits, restart and token refresh")


def check_managed_install(host, probe, library, root):
    with RustHost(host, root / "baseline"):
        pass
    database = copy_store(root / "baseline", root / "blood") / DB_FILE
    source = root / "source"
    skill = source / "skills" / "demo"
    skill.mkdir(parents=True)
    (skill / "SKILL.md").write_text("---\nname: demo\ndescription: Disposable skill\n---\n\n# Demo\n")
    env = {"SAKTI_BLOOD_PLAN_DB": str(database), "SAKTI_BLOOD_DATA_DIR": str(database.parent),
           "SAKTI_BLOOD_SKILL_CATALOG_FIXTURE": str(source)}
    route = "/v1/skills/managed"

    def send(call, method, path, status, body=None):
        reply = call(json.dumps(envelope(method, path, body)).encode())
        assert reply["status"] == status, (method, path, reply)
        return reply["body"]

    request = {"source": "example/skills", "slug": "demo"}
    with iroh_host(probe, library, database, plan_env=env) as (call, _):
        installed = send(call, "POST", route, 201, request)
        assert installed == {**request, "id": installed["id"], "name": "demo", "enabled": False}
        assert send(call, "POST", route, 200, request) == installed
        enabled = send(call, "PUT", f"{route}/{installed['id']}", 200, {"enabled": True})
        assert enabled == {**installed, "enabled": True}
    with iroh_host(probe, library, database, plan_env=env) as (call, _):
        [listed] = send(call, "GET", route, 200)["skills"]
        assert {key: listed[key] for key in enabled} == enabled
        assert listed["skill_id"] == enabled["id"] and listed["revision"] > 0
        assert send(call, "POST", route, 200, request) == enabled
    print("Managed Skills Iroh passed: canonical install, enablement and replay after restart")


if __name__ == "__main__":
    args = sys.argv[1:]
    managed = args[:1] == ["--managed"]
    if managed:
        args = args[1:]
    if len(args) != 3:
        raise SystemExit("usage: skills_catalog.py [--managed] HOST_BINARY PROBE_BINARY LIBHOST_BLOOD_SO")
    with TemporaryDirectory(prefix="sakti-skills-catalog-") as directory:
        scenario = check_managed_install if managed else run
        scenario(*(Path(value).resolve() for value in args), Path(directory))
