#!/usr/bin/env python3
"""Offline Vibe ACP probe. A replay is recorded before failing closed."""
import json
import os
from pathlib import Path
import sys

calls = Path(os.environ["VIBE_HOME"]).parent / "calls"
responses = {
    "initialize": {
        "protocolVersion": 1,
        "agentInfo": {"name": "@mistralai/mistral-vibe", "version": "3.2.1"},
    },
    "_auth/status": {"authenticated": True, "configError": None},
    "session/new": {"sessionId": "probe", "configOptions": []},
}
for line in sys.stdin:
    request = json.loads(line)
    method = request["method"]
    with calls.open("a") as log:
        print(method, file=log)
    if method not in responses:
        sys.exit(1)
    print(json.dumps({"jsonrpc": "2.0", "id": request["id"], "result": responses[method]}), flush=True)
