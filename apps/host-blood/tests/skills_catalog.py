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


if __name__ == "__main__":
    if len(sys.argv) != 4:
        raise SystemExit("usage: skills_catalog.py HOST_BINARY PROBE_BINARY LIBHOST_BLOOD_SO")
    with TemporaryDirectory(prefix="sakti-skills-catalog-") as directory:
        run(*(Path(value).resolve() for value in sys.argv[1:]), Path(directory))
