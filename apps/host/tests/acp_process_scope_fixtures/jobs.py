"""Disposable user-manager fixture: ordinary process groups and sessions."""
from pathlib import Path
import json
import os
import sys
import time

root = Path(sys.argv[1])
operation = sys.argv[2]
folder = root / operation
receipt = json.loads((root / "acp-scopes" / f"worker-{operation}.json").read_bytes())
assert receipt["operation"] == operation and receipt["invocation"] and not receipt["empty"]
scope = "0::" + receipt["group"]


def mark(name):
    assert Path("/proc/self/cgroup").read_text().strip() == scope
    assert "NoNewPrivs:\t1" in Path("/proc/self/status").read_text()
    tmp = folder / f"{name}.tmp"
    tmp.write_text(str(os.getpid()))
    tmp.rename(folder / name)


assert os.getpid() == os.getpgrp()
mark("direct")
if os.fork() == 0:
    os.setpgid(0, 0)
    assert os.getpgrp() == os.getpid()
    mark("group")
    if os.fork() == 0:
        os.setsid()
        assert os.getsid(0) == os.getpid()
        mark("detached")
        time.sleep(75)
        os._exit(0)
    # Leave one adopted zombie as well as a live detached descendant.
    if os.fork() == 0:
        mark("short")
        os._exit(0)
    os._exit(0)
deadline = time.monotonic() + 70
while time.monotonic() < deadline:
    if (folder / "done").exists():
        sys.exit(0)
    time.sleep(0.02)
sys.exit(1)
