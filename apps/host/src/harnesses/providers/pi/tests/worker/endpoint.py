"""Isolated stdio MCP peer, never a project-selected executable."""
import json
import os
from pathlib import Path
import sys

base = Path(__file__).resolve().parent
assert sys.argv[1:] == [str(Path.cwd()), "opaque $HOME ; literal"]
assert not any(k.startswith("SAKTI_") or k.endswith("_API_KEY") for k in os.environ)
assert os.getpgrp() == int((base / "pid").read_text())
names = ["codedb_context", "codedb_explain", "codedb_callpath", "codedb_list_dir",
         "codedb_status", "codedb_search", "codedb_symbol", "codedb_callers",
         "codedb_outline", "codedb_read", "foreign"]
case = (base / "case").read_text()
if case == "codedb-core":
    names = names[:5]
if case == "codedb-incomplete":
    names.remove("codedb_context")
for line in sys.stdin:
    frame = json.loads(line)
    assert frame["jsonrpc"] == "2.0"
    method = frame["method"]
    if method == "initialize":
        if case == "codedb-down":
            sys.exit(0)
        result = {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}},
                  "serverInfo": {"name": "fixture", "version": "1"}}
    elif method == "notifications/initialized":
        continue
    elif method == "tools/list":
        result = {"tools": [{"name": name, "inputSchema": {"type": "object"}} for name in names]}
    elif method == "tools/call":
        assert frame["params"] == {"name": "codedb_status", "arguments": {}}
        with (base / "mcp-calls").open("a") as calls:
            calls.write(str(Path.cwd()) + "\n")
        stale = case == "codedb-stale"
        result = {"content": [{"type": "text", "text": "PRIVATE stale" if stale else "PRIVATE ready"}],
                  "isError": stale}
    else:
        raise AssertionError(method)
    print(json.dumps({"jsonrpc": "2.0", "id": frame["id"], "result": result}), flush=True)
