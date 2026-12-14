#!/bin/sh
set -eu
# Use -c (not python stdin) so ACP still owns the original stdin.
exec python3 -c "$(cat <<'PY'
import json
import os
import pathlib
import signal
import sys
import time
import tomllib

def receive():
    return json.loads(sys.stdin.readline())

def emit(**fields):
    print(json.dumps({"jsonrpc": "2.0", **fields}), flush=True)

def request(method):
    message = receive()
    assert message["jsonrpc"] == "2.0" and message["method"] == method
    return message["id"], message["params"]

def chunk(text, session="fixture-session"):
    emit(method="session/update", params={
        "sessionId": session,
        "update": {"sessionUpdate": "agent_message_chunk",
                   "content": {"type": "text", "text": text}},
    })

# Inspect the actual ACP content blocks, never a reconstruction from the HTTP
# transcript. Test-only rendezvous files live outside the empty model cwd.
compare = "Compare the registered pair."
narrow = "Which field is in the API now?"
no_evidence = "Try a missing evidence path."
plain = "Continue without Projects."
chosen_paths = {"api": "src/route impl.rs", "desktop": "ui/render view.ts"}

def json_block(prefix):
    matches = [b["text"][len(prefix):] for b in blocks[:-1]
               if b.get("type") == "text" and b["text"].startswith(prefix)]
    assert len(matches) <= 1
    return json.loads(matches[0]) if matches else None

def await_marker(name):
    deadline = time.monotonic() + 20
    while not (signals / name).exists():
        assert time.monotonic() < deadline, f"smoke did not create {name}"
        time.sleep(.05)

def project_turn():
    inventory = json_block("Project inventory (JSON):\n")
    evidence = json_block("Repository evidence (JSON):\n")
    history = json_block("Prior conversation (JSON):\n")
    expected = {"api", "desktop"} if text == compare else {"api"}
    legacy = [{"role": "user", "text": "Legacy greeting"},
              {"role": "assistant", "text": "Legacy answer"}]
    if history is not None and text != no_evidence:
        assert history == legacy, "ineligible or out-of-order exchange sent to model"
    all_blocks = json.dumps(blocks, ensure_ascii=False)
    for forbidden in ("UNTRACKED-CONTENT", "DIRTY-WORKTREE", "SYMLINK-DESTINATION",
                      "BINARY-CONTENT", "OVERSIZE-CONTENT", "THIRD-PROJECT-ONLY",
                      "private old partial"):
        assert forbidden not in all_blocks
    if text != compare:
        assert compare not in all_blocks and "WIDE-ANSWER" not in all_blocks

    if text == plain:
        assert history == legacy and inventory is None and evidence is None
        chunk("Plain answer.")
        return
    if inventory is not None:
        assert evidence is None
        assert len(inventory) == len(expected) and {p["name"] for p in inventory} == expected
        candidates = []
        for project in inventory:
            name, paths = project["name"], project["paths"]
            assert chosen_paths[name] in paths
            assert len(paths) == len(set(paths)) <= 256
            assert len(json.dumps(paths, ensure_ascii=False, separators=(",", ":")).encode()) <= 12 * 1024
            assert not set(paths) & {"untracked.txt", "outside-link.txt", "binary.txt",
                                     "large.txt", "vendor/module", "only-third.txt"}
            assert "root_path" not in project
            candidates.append({"project_id": project["project_id"], "path": chosen_paths[name]})
        invalid = [{"project_id": inventory[0]["project_id"], "path": bad}
                   for bad in ("../outside.txt", "outside-link.txt", "untracked.txt",
                               "large.txt", "binary.txt", "invented.txt")]
        invalid.append({"project_id": "00000000-0000-4000-8000-000000000001", "path": chosen_paths["api"]})
        files = invalid if text == no_evidence else candidates + invalid
        # Include an otherwise plausible duplicated selection; never emit a
        # duplicate excerpt or open an arbitrary filesystem path.
        if text != no_evidence:
            files.append(candidates[0])
        selection = json.dumps({"files": files})
        if text == compare:
            chunk(selection[:10])
            # A response proves the preceding intermediate chunk was consumed.
            emit(id="sync", method="session/request_permission", params={"sessionId": "fixture-session"})
            assert receive()["result"]["outcome"]["outcome"] == "cancelled"
            (signals / "selection-ready").touch()
            await_marker("continue-selection")
            selection = selection[10:]
        chunk(selection)
        return

    assert text != no_evidence, "invented paths must not result in an answer pass"
    assert history == legacy and evidence is not None
    assert len(evidence) == len(expected) and {r["name"] for r in evidence} == expected
    cites = []
    for row in evidence:
        name = row["name"]
        expected_content = ("DESKTOP-COMMITTED-v1" if name == "desktop" else
                            "API-COMMITTED-v1" if text == compare else "API-COMMITTED-v2")
        assert row["path"] == chosen_paths[name] and expected_content in row["text"]
        assert "root_path" not in row
        assert sum(len(r["text"].encode()) for r in evidence if r["name"] == name) <= 16 * 1024
        cites.append(f"{name}:{row['path']}@{row['commit']}")
    assert sum(len(r["text"].encode()) for r in evidence) <= 64 * 1024
    chunk(("WIDE-ANSWER " if text == compare else "NARROW-ANSWER ") + "; ".join(sorted(cites)))

cwd = pathlib.Path.cwd()
signals = pathlib.Path(os.environ["SAKTI_HOST_DATA_DIR"])
if cwd.name == "plan-cwd":
    assert not any(cwd.iterdir())
home = pathlib.Path(os.environ["VIBE_HOME"])
assert cwd.name in ("plan-cwd", "probe-cwd") or "proposal-cwd" in cwd.parts
assert home == pathlib.Path(os.environ["SAKTI_HOST_DATA_DIR"]).resolve() / "vibe-home"
config = tomllib.loads((home / "config.toml").read_text())
assert config["enabled_tools"] == ["re:^$"]
assert config["disabled_tools"] == ["*"]
assert config["enable_connectors"] is False and config["enable_mcp"] is False
assert json.loads(os.environ["VIBE_ENABLED_TOOLS"]) == ["re:^$"]

i, init = request("initialize")
assert init["protocolVersion"] == 1
emit(id=i, result={"protocolVersion": 1, "agentCapabilities": {}, "authMethods": [],
                   "agentInfo": {"name": "@mistralai/mistral-vibe", "version": "3.2.1"}})
i, _ = request("_auth/status")
emit(id=i, result={"authenticated": True, "configError": None})
i, new = request("session/new")
assert new == {"cwd": str(cwd), "mcpServers": []}
emit(id=i, result={"sessionId": "fixture-session"})

if cwd.name == "probe-cwd":
    sys.exit(0)
i, prompt = request("session/prompt")
assert prompt["sessionId"] == "fixture-session"
blocks = prompt["prompt"]
assert blocks[-1]["type"] == "text"
assert len(blocks) == 3
assert blocks[-1]["text"].startswith("Current user message (JSON string): ")
text = json.loads(blocks[-1]["text"].split(": ", 1)[1])
if "proposal-cwd" in cwd.parts:
    chunk("null")
    emit(id=i, result={"stopReason": "end_turn"})
    sys.exit(0)
# Decode the shared RunPort envelope before running the original scope assertions.
assert blocks[1]["text"].startswith("Completed Host exchanges (JSON): ")
pairs = json.loads(blocks[1]["text"].split(": ", 1)[1])
instructions = blocks[0]["text"]
blocks = []
if pairs:
    history = [{"role": role, "text": pair[role]} for pair in pairs for role in ("user", "assistant")]
    blocks.append({"type": "text", "text": "Prior conversation (JSON):\n" + json.dumps(history)})
for line in instructions.splitlines():
    if line.startswith(("Project inventory (JSON):", "Repository evidence (JSON):", "Selected Projects (JSON):")):
        label, value = line.split(": ", 1)
        blocks.append({"type": "text", "text": label + ":\n" + value})
    else:
        assert not any(word in line for word in ("DIRTY-WORKTREE", "UNTRACKED-CONTENT", "private old partial"))
blocks.append({"type": "text", "text": text})
if text == "  Remember Cedar.  ":
    assert len(blocks) == 1
    emit(id="permission-1", method="session/request_permission", params={"sessionId": "fixture-session"})
    assert receive() == {"jsonrpc": "2.0", "id": "permission-1",
                         "result": {"outcome": {"outcome": "cancelled"}}}
    emit(id="unsupported-1", method="fs/read_text_file", params={})
    assert receive()["error"]["code"] == -32601
    chunk("WRONG SESSION", "other")
    chunk("Stored ")
    deadline = time.monotonic() + 15
    while not (signals / "continue-first").exists():
        assert time.monotonic() < deadline, "smoke did not release the held reply"
        time.sleep(0.1)
    chunk("Cedar.")
elif text == "Crash this child":
    chunk("failed partial")
    os.kill(os.getpid(), signal.SIGKILL)
elif text == "Unauthenticated":
    emit(id=i, error={"code": -32000, "message": "PRIVATE PROVIDER DETAIL"})
    sys.exit(0)
elif text in ("Interrupt this turn", "Graceful interruption"):
    (signals / "active.pid").write_text(str(os.getpid()))
    chunk("unfinished partial" if text == "Interrupt this turn" else "graceful partial")
    # Exit on pipe closure if the OS abruptly kills the Host.
    sys.stdin.read()
    sys.exit(0)
elif text == "What was the label?":
    assert len(blocks) == 2 and blocks[0]["type"] == "text"
    prefix, history = blocks[0]["text"].split("\n", 1)
    assert prefix == "Prior conversation (JSON):"
    assert json.loads(history) == [
        {"role": "user", "text": "  Remember Cedar.  "},
        {"role": "assistant", "text": "Stored Cedar."},
    ]
    chunk("The label was Cedar.")
elif text in (compare, narrow, no_evidence, plain):
    project_turn()
else:
    raise AssertionError("unexpected fixture prompt")
emit(id=i, result={"stopReason": "end_turn"})
PY
)"
