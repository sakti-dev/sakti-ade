#!/usr/bin/env python3
"""Offline pi-acp and native argv witnesses. No login, network or real model."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile


def launch():
    # Never change the Rust runner's environment or use a user's Pi home.
    with tempfile.TemporaryDirectory(prefix="pi-review-") as name:
        root = Path(name).resolve()
        (root / "python3").symlink_to(sys.executable)
        shutil.copyfile(__file__, root / "node")
        (root / "node").chmod(0o700)
        shutil.copyfile(__file__, root / "pi-custom")
        (root / "pi-custom").chmod(0o700)
        # A user's home can contain both directories above the private Verify cwd.
        (root / ".pi").mkdir()
        (root / ".agents").mkdir()
        env = dict(PATH=name + os.pathsep + os.environ["PATH"], HOME=name, TMPDIR=name,
                   PI_CODING_AGENT_DIR=str(root / "profile"), SAKTI_REVIEW_PEER=name,
                   SAKTI_PI_BIN=str(root / "pi-custom"))
        result = subprocess.run([sys.argv[2], "--exact", sys.argv[3], "--ignored", "--nocapture"],
                                env=env, cwd=root, timeout=120, check=False)
        assert result.returncode == 0 and (root / "verified").is_file()


def emit(**frame):
    print(json.dumps(frame), flush=True)


def native():
    data = next(path for path in Path.cwd().parents if (path / "harnesses/pi/case").is_file())
    base = data / "harnesses/pi"
    case = (base / "case").read_text()
    assert not os.listdir(".") and Path.cwd().name.startswith("verify-")
    for line in sys.stdin:
        call = json.loads(line)
        method = call["type"]
        result = None
        model = "other/model" if case == "foreign" else "kei/glm-5.3-flash"
        provider, model_id = model.split("/", 1)
        if method == "get_available_models":
            result = {"models": [{"provider": provider, "id": model_id}]}
        elif method == "get_state":
            result = {"sessionId": "fresh", "isStreaming": False, "isCompacting": False,
                      "pendingMessageCount": 0, "model": {"provider": provider, "id": model_id}}
        elif method == "set_model":
            assert call["provider"] == provider and call["modelId"] == model_id
        elif method == "prompt":
            assert "Never invoke tools" in call["message"]
            (base / "prompted").touch(exist_ok=False)
            result = {"disposition": "started"}
        else:
            assert method in ("set_auto_retry", "set_auto_compaction")
        emit(type="response", id=call["id"], command=method, success=True, data=result)
        if method != "prompt":
            continue
        verdict = '{"verdict":"passed","summary":"Evidence checked."}'
        footer = "\n\n— Kei Inference · @KeiInferenceBot"
        if case == "extra":
            footer += "\nextra"
        if case == "unsafe":
            verdict = '{"verdict":"passed","summary":"See /private"}'
        if case == "schema":
            verdict = '{"verdict":"passed","summary":"Checked","extra":true}'
        if case == "over":
            verdict += " " * 32768
        emit(type="message_end", message={"role":"assistant", "provider":provider,
             "model": "other" if case == "drift" else model_id,
             "stopReason":"length" if case == "cut" else "stop",
             "content":[{"type":"text", "text":verdict + footer}]})
        emit(type="agent_end")
        emit(type="agent_settled")


if Path(__file__).name == "pi-custom":
    assert sys.argv[1:] == ["--mode", "rpc", "--no-session", "--no-extensions",
                            "--no-skills", "--no-prompt-templates", "--no-themes",
                            "--no-context-files", "--no-approve", "--offline", "--no-tools"]
    native()
else:
    launch()
