"""Only the test binary injects this endpoint. No real credentials or network."""
import json
import os
from pathlib import Path
import sys
import time

source = Path.cwd()
home = Path(os.environ["HOME"])
assert source.name == "source" and home == source.parent / "home"
assert sys.argv[1:] == [
    str(source), "mcp", "--no-telemetry", "--config-file", str(home / "config")
]
assert (home / "config").read_text() == "max_versions = 1\n"
assert os.environ["CODEDB_NO_TELEMETRY"] == "1"
assert os.environ["CODEDB_NO_CLI_DAEMON"] == "1"
assert os.environ["CODEDB_MCP_LEAN"] == "1"
assert os.environ["PATH"] == "/dev/null"
assert set(os.environ) <= {
    "HOME", "PATH", "LC_CTYPE", "CODEDB_NO_TELEMETRY", "CODEDB_NO_CLI_DAEMON",
    "CODEDB_MCP_LEAN", "CODEDB_ALLOW_TEMP", "CODEDB_TOOLS_PROFILE",
}
assert not (home / ".codedb").exists()
(home / "scanner-pid").write_text(str(os.getpid()))
files = {}
for p in source.rglob("*"):
    assert not p.is_symlink()
    if p.is_file():
        files[p.relative_to(source).as_posix()] = p.read_text()
assert "main.rs" in files
assert all("PRIVATE_SENTINEL" not in contents for contents in files.values())


def answer(result):
    print(json.dumps({"jsonrpc": "2.0", "id": frame["id"], "result": result}), flush=True)


def respond(text, failed=False):
    answer({"content": [{"type": "text", "text": text}], "isError": failed})


for line in sys.stdin:
    frame = json.loads(line)
    if frame["method"] == "initialize":
        p = frame["params"]
        assert p["capabilities"] == {}
        assert p["clientInfo"]["name"] == "sakti-worker"
        answer({
            "serverInfo": {"name": "codedb", "version": "0.2.5866"},
            "protocolVersion": p["protocolVersion"], "capabilities": {"tools": {}},
        })
        continue
    if frame["method"] == "notifications/initialized":
        continue
    assert frame["method"] == "tools/call"
    p = frame["params"]
    assert set(p) == {"name", "arguments"}
    tool = p["name"]
    args = p["arguments"]
    assert "project" not in args
    if tool == "codedb_status":
        if "index_failure.rs" in files:
            respond("PRIVATE_SENTINEL", True)
        else:
            respond("codedb status:\n  scan: ready\n  outlines: 1\n")
    elif tool == "codedb_context":
        assert args["semantic"] == "local"
        respond(f"{source}/main.rs: {files['main.rs']}")
    elif tool == "codedb_search":
        if args["query"] in {"pause", "block"}:
            (home / "blocked").write_text(str(os.getpid()))
            while not (home / "release").exists():
                time.sleep(0.01)
            respond("old-index-result")
        else:
            respond("\n".join(s for s in files.values() if args["query"] in s) or "no matches")
    elif tool == "codedb_read":
        respond(files[args["path"]])
    else:
        raise AssertionError(tool)
