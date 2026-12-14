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
        entry = root / "dist/bundle/cli.js"
        entry.parent.mkdir(parents=True)
        entry.write_text("offline")
        entry.chmod(0o700)
        (root / "pi").symlink_to(entry)
        (root / "package.json").write_text(json.dumps({
            "name": "@earendil-works/pi-coding-agent", "version": "0.99.0",
            "bin": {"pi": "dist/bundle/cli.js"}}))
        (root / "python3").symlink_to(sys.executable)
        shutil.copyfile(__file__, root / "node")
        (root / "node").chmod(0o700)
        # .pi in a cwd ancestor intentionally blocks production launches.
        env = dict(PATH=name + os.pathsep + os.environ["PATH"], HOME=name,
                   PI_CODING_AGENT_DIR=str(root / "profile"), SAKTI_REVIEW_PEER=name)
        result = subprocess.run([sys.argv[2], "--exact", sys.argv[3], "--ignored", "--nocapture"],
                                env=env, cwd=root, timeout=120, check=False)
        assert result.returncode == 0 and (root / "verified").is_file()


def emit(**frame):
    print(json.dumps(dict(jsonrpc="2.0", **frame)), flush=True)


def update(kind, text, sid="fresh"):
    change = {"sessionUpdate": kind, "content": {"type": "text", "text": text}}
    emit(method="session/update", params=dict(sessionId=sid, update=change))


def bridge():
    base = Path(__file__).resolve().parents[4]
    case = (base / "case").read_text()
    model = "other/model" if case == "foreign" else "kei/glm-5.3-flash"
    assert Path(os.environ["SAKTI_PI_NODE"]).read_bytes() == Path(__file__).read_bytes()
    assert not any(k in os.environ for k in ("SAKTI_PI_PLAN_SESSION", "SAKTI_PI_LIFECYCLE_EXTENSION"))
    for method in ("initialize", "session/new", "session/prompt"):
        frame = json.loads(sys.stdin.readline())
        assert frame["method"] == method
        params = frame["params"]
        if method == "initialize":
            assert params["clientCapabilities"] == {}
            emit(id=frame["id"], result=dict(protocolVersion=1, agentCapabilities={},
                                             agentInfo=dict(name="pi-acp", version="0.0.36")))
        elif method == "session/new":
            assert params == dict(cwd=os.getcwd(), mcpServers=[])
            assert not os.listdir(".") and Path.cwd().name.startswith("verify-")
            subprocess.run([os.environ["PI_ACP_PI_COMMAND"], "--mode", "rpc", "--no-themes"],
                           stdin=subprocess.DEVNULL, check=True, timeout=5)
            config = dict(id="model", category="model", type="select", currentValue=model,
                          options=[dict(value=model, name=model)])
            emit(id=frame["id"], result=dict(sessionId="fresh", configOptions=[config]))
        else:
            assert set(params) == {"sessionId", "prompt"} and params["sessionId"] == "fresh"
            assert len(params["prompt"]) == 3
            assert "Never invoke tools" in params["prompt"][0]["text"]
            assert params["prompt"][1]["text"].endswith("[]")
            (base / "prompted").touch(exist_ok=False)
            update("agent_thought_chunk", "not a verdict")
            update("agent_message_chunk", "wrong session", "other")
            if case == "drift":
                emit(method="session/update", params=dict(sessionId="fresh", update=dict(
                    sessionUpdate="current_model_update", currentModelId="other/model")))
            verdict = '{"verdict":"passed","summary":"Evidence checked."}'
            footer = "\n\n— Kei Inference · @KeiInferenceBot"
            if case == "extra":
                footer += "\nextra"
            if case == "unsafe":
                verdict = '{"verdict":"passed","summary":"See /private"}'
            if case == "schema":
                verdict = '{"verdict":"passed","summary":"Checked","extra":true}'
            if case == "over":
                verdict += " " * (32768 - len(verdict))
            for chunk in (verdict[:12], verdict[12:], footer[:8], footer[8:]):
                update("agent_message_chunk", chunk)
            emit(id=frame["id"], result=dict(stopReason="max_tokens" if case == "cut" else "end_turn"))


if Path(__file__).name == "node":
    assert sys.argv[1] == os.environ["SAKTI_PI_ENTRY"]
    assert sys.argv[2:] == ["--mode", "rpc", "--no-session", "--no-tools", "--no-extensions",
                            "--no-skills", "--no-prompt-templates", "--no-themes",
                            "--no-context-files", "--no-approve", "--offline"]
elif sys.argv[1:] and sys.argv[1] == "launch":
    launch()
else:
    bridge()
