"""Adapt the pinned Vibe Bash tool's CodeDB invocation to a direct child."""

import asyncio
import contextlib
import json
import os
from pathlib import Path
import shlex

from mistralai_vibe_local_harness.vibe import _shell_tools


_run_bash = _shell_tools.run_bash
_bin = Path(__file__).resolve().parent.parent / "sakti-codedb"


async def run_bash(args, config, *, session=None, timeout_advice=None):
    # Vibe's normal Bash launcher requests a new process session. This one
    # operation is already authorized by the Worker's scoped Host broker.
    try:
        words = shlex.split(args.command)
    except ValueError:
        words = []
    if (
        config.sandbox is not None
        or len(words) != 4
        or words[:2] != ["sakti-tool", "call"]
    ):
        return await _run_bash(
            args, config, session=session, timeout_advice=timeout_advice
        )

    # Interpret one argv only. Keep the tool allowlist, argument validation,
    # peer checks and worktree authority in the existing Rust broker.
    if not isinstance(json.loads(words[3]), dict):
        raise ValueError("CodeDB arguments must be a JSON object")
    process = await asyncio.create_subprocess_exec(
        _bin / "sakti-tool",
        *words[1:],
        cwd=config.workspace.cwd,
        env={"PATH": str(_bin), "TOKIO_WORKER_THREADS": "1"},
        stdin=asyncio.subprocess.DEVNULL,
        stdout=asyncio.subprocess.PIPE,
        stderr=asyncio.subprocess.PIPE,
    )
    try:
        stdout, stderr = await asyncio.wait_for(
            process.communicate(), timeout=args.timeout_seconds
        )
    finally:
        if process.returncode is None:
            with contextlib.suppress(ProcessLookupError):
                process.kill()
            await process.wait()

    return _shell_tools.BashResult(
        command=args.command,
        stdout=stdout.decode(errors="replace"),
        stderr=stderr.decode(errors="replace"),
        returncode=process.returncode,
        was_truncated=False,
    )


_shell_tools.run_bash = run_bash
