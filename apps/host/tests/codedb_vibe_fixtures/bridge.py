#!/usr/bin/env python3
"""Test-only MCP endpoint. Accept a literal argv and one fixed, scoped read."""
import json
import os
from pathlib import Path
import sys

cwd = Path.cwd()
assert sys.argv[1:] == [str(cwd), "one literal; $HOME"]
assert "MISTRAL_API_KEY" not in os.environ
tools = ["context", "explain", "callpath", "list_dir", "status",
         "search", "symbol", "callers", "outline", "read"]
ready = False
for line in sys.stdin:
    req = json.loads(line)
    assert req["jsonrpc"] == "2.0"
    method = req["method"]
    if method == "initialize":
        result = dict(protocolVersion=req["params"]["protocolVersion"],
                      capabilities={"tools": {}}, serverInfo=dict(name="codedb", version="test"))
    elif method == "notifications/initialized":
        ready = True
        continue
    elif method == "tools/list":
        assert ready
        result = dict(tools=[dict(name="codedb_" + name, inputSchema={"type": "object"})
                             for name in tools])
    elif method == "tools/call":
        assert ready and req["params"] == {"name": "codedb_read", "arguments": {"path": "sentinel"}}
        cold = (cwd / "cold").exists()
        text = "index_not_ready" if cold else (cwd / "sentinel").read_text()
        result = dict(content=[dict(type="text", text=text)], isError=cold)
    else:
        raise AssertionError(method)
    print(json.dumps(dict(jsonrpc="2.0", id=req["id"], result=result)), flush=True)
