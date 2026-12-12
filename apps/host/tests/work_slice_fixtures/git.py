"""Pause only the real Worker worktree add, never the Build or pin read."""
import os
from pathlib import Path
import subprocess
import sys
import time

case = Path(__file__).parent
args = [str(case / "build-git"), *sys.argv[1:]]
parent = os.getppid()


def pause(point):
    hold = case / ("hold-" + point)
    if not hold.exists():
        return
    (case / ("reached-" + point)).touch()
    end = time.monotonic() + 25
    while hold.exists() and os.getppid() == parent and time.monotonic() < end:
        time.sleep(.02)
    if os.getppid() != parent or hold.exists():
        sys.exit(1)


if "worktree" in args and "add" in args and any(a.startswith("sakti/w/") for a in args):
    pause("claim")
    status = subprocess.run(args, timeout=15, check=False).returncode
    if status == 0:
        pause("created")
    sys.exit(status)
os.execv(args[0], args)
