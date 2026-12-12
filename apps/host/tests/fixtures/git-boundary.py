"""Called with an absolute Python shebang, including when Git plumbing clears PATH."""
import os
from pathlib import Path
import subprocess
import sys
import time

case = Path(__file__).parent
argv = [str(case / "real-git"), *sys.argv[1:]]
parent = os.getppid()


def pause(boundary):
    hold = case / ("hold-" + boundary)
    if not hold.exists():
        return
    (case / ("reached-" + boundary)).touch()
    end = time.monotonic() + 18
    while hold.exists():
        if os.getppid() != parent or time.monotonic() > end:
            sys.exit(1)
        time.sleep(.02)


if argv[-4:] == ["rev-parse", "--verify", "--end-of-options", "refs/heads/main^{commit}"]:
    pause("validation")
if "worktree" in argv and "add" in argv:
    # Git has fully exited and closed its index; the Host is still waiting
    # on this process and cannot commit the next ledger write yet.
    result = subprocess.run(argv, timeout=12, check=False)
    if result.returncode == 0:
        with (case / "created").open("a") as out:
            print(argv[-2], file=out)
        pause("worktree")
    sys.exit(result.returncode)
os.execv(argv[0], argv)
