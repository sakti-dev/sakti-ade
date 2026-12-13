"""Controlled provider. Only the tested sakti-tool is resolved via PATH."""
import json
import os
from pathlib import Path
import subprocess
import sys

folder = Path(os.environ["VIBE_HOME"]) / "sakti-codedb"
assert os.environ["PATH"].split(os.pathsep)[0] == str(folder)
assert os.environ["VIBE_ENABLE_MCP"] == "false"
assert os.getpid() == os.getpgrp()
for line in sys.stdin:
    case = json.loads(line)
    env = {
        "PATH": case.get("other_bin", str(folder)),
        "TOKIO_WORKER_THREADS": "1",
        "MISTRAL_API_KEY": "DUMMY_TEST_KEY",
    }
    try:
        p = subprocess.run(
            ["sakti-tool", *case["argv"]],
            env=env, cwd=case.get("cwd"), text=True, capture_output=True,
            input=case.get("stdin", ""), timeout=24, check=False,
        )
    except FileNotFoundError:
        print(json.dumps({"missing": True}), flush=True)
        continue
    assert p.stderr == ""
    print(json.dumps({"code": p.returncode, "result": json.loads(p.stdout) if p.stdout else None}),
          flush=True)
