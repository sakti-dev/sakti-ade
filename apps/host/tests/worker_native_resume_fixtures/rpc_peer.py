#!/usr/bin/env python3
"""Private synthetic RPC dialect, no external calls."""
import json
import os
from pathlib import Path
import sys
import uuid

os.umask(0o077)
store = Path(sys.argv[1])
session = store / "session"


def mark(value):
    with (store.parent.parent / "rpc-trace").open("a") as f:
        print(value, file=f)


mark("start")
old = json.loads(input())["restore"]
if old is None:
    mark("open")
    identity = str(uuid.uuid4())
    with session.open("x") as out:
        json.dump({"id": identity, "adapter": "antigravity", "cwd": os.getcwd()}, out)
else:
    mark("restore")
    assert old == json.loads(session.read_text())["id"]
    identity = old
print(json.dumps({"id": identity}), flush=True)
prompt = json.loads(input())["prompt"]
task = json.JSONDecoder().raw_decode(prompt.split("Approved Work Slice (JSON): ", 1)[1])[0]
if old is None:
    assert "worker_chat" not in task
else:
    assert task["worker_chat"] == {"current": {"sequence": 1, "text": "second"}}
mark("prompt")
print(json.dumps({"text": "second reply" if old else "first"}), flush=True)
assert not sys.stdin.buffer.read()
