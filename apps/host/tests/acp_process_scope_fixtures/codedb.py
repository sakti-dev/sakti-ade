"""Controlled CodeDB backend for the joined Worker ACP contract."""
import json
import os
from pathlib import Path
import sys

source = Path.cwd()
assert source.name == "source" and (source / "tracked").read_text() == "base\n"
assert not (source / ".git").exists()
assert os.environ["CODEDB_NO_TELEMETRY"] == "1"
assert "MISTRAL_API_KEY" not in os.environ
for line in sys.stdin:
    req = json.loads(line)
    method = req["method"]
    params = req.get("params", {})
    if method == "initialize":
        result = {"protocolVersion": params["protocolVersion"], "capabilities": {"tools": {}},
                  "serverInfo": {"name": "codedb", "version": "0.2.5866"}}
    elif method == "notifications/initialized":
        continue
    else:
        assert method == "tools/call"
        if params["name"] == "codedb_status":
            assert not params["arguments"]
            data = "codedb status:\n scan: ready\n outlines: 1\n"
        else:
            assert params == {"name": "codedb_read", "arguments": {"path": "tracked"}}
            data = (source / "tracked").read_text()
        result = {"content": [{"type": "text", "text": data}], "isError": False}
    print(json.dumps({"jsonrpc": "2.0", "id": req["id"], "result": result}), flush=True)
