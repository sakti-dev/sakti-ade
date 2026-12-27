"""Standalone fake ACP script passed to Python inside the restricted sandbox."""

import itertools
import json
import os
import re
import sys
import time


SESSION = "restricted-worker-fixture"
CALL_IDS = itertools.count(100)


def send(frame):
    print(json.dumps({"jsonrpc": "2.0", **frame}), flush=True)


def prompt(params):
    transport = params["_meta"]["saktiTools"]
    text = json.dumps(params)
    project = re.search(r"Project ID: ([a-f0-9-]+)", text)[1]
    names = next((json.loads(arg.removeprefix("scan-names:")) for arg in sys.argv[2:]
                  if arg.startswith("scan-names:")), [])
    name_index = int("(desktop-slice)" in text)
    check_scan(transport, project, names[name_index] if names else None)
    if "web-fetch" in sys.argv[2:]:
        seeded = call_code(transport, "store('restricted-receipt', 'persisted'); return true;")
        assert json.loads(seeded) is True, seeded
        retained = call_code(transport, "return load('restricted-receipt');")
        assert json.loads(retained) == "persisted", retained
        web = json.loads(call_code(
            transport, "return await web_fetch({url:'https://example.test/report',timeout_ms:8000});",
        ))
        assert web["final_url"] == "https://example.test/summary", web
        assert web["content"] == "\u03b1" * 300 and not web["truncated"], web
    desktop = "(desktop-slice)" in text
    if desktop:
        assert write(transport, project, "DENIED.md") == "denied"
    path = "ACCEPTANCE.md" if "(acceptance-slice)" in text else "RESULT.md"
    assert write(transport, project, path) == "written"
    if "structured" in sys.argv[2:] and path == "RESULT.md":
        edit = {
            "project": project, "path": path,
            "edits": [{"old_text": "guarded", "new_text": "approved structured edit"}],
        }
        assert mutate(transport, "workspace_edit_text", edit) == "written"
        page = json.loads(call_code(transport, "return await read({path:'RESULT.md',format:'anchored'});"))
        assert page["anchored_content"] == f"[RESULT.md#{page['tag']}]\n1:approved structured edit", page
        noop = f"[RESULT.md#{page['tag']}]\nPUT 1.=1:\n+approved structured edit"
        noop_call = "try { await hashline_edit(" + json.dumps({"input": noop}) + "); } catch (error) { return String(error); }"
        assert "produced no change" in call_code(transport, noop_call)
        edit_text = f"[RESULT.md#{page['tag']}]\nPUT 1.=1:\n+approved hashline edit"
        assert mutate(transport, "hashline_edit", {"input": edit_text}) == "written"
        assert mutate(transport, "edit", {
            "project": project, "path": path, "oldText": "approved hashline edit", "newText": "approved canonical edit",
        }) == "written"
        foreign = {"project": "foreign", "path": "FOREIGN.md", "content": "denied"}
        denied = call_code(
            transport, "try { await write(" + json.dumps(foreign) + "); return 'written'; }"
            "catch (error) { return String(error); }",
        )
        assert "invalid_request" in denied or "forbidden" in denied or "unknown_project" in denied, denied
        assert mutate(transport, "write", {"project": project, "path": "CANONICAL.md", "content": "approved write\n"}) == "written"
        canonical_patch = "*** Begin Patch\n*** Add File: CANONICAL-PATCH.md\n+approved canonical patch\n*** End Patch"
        assert mutate(transport, "apply_patch", {"input": canonical_patch}) == "written"
        patch = (
            "*** Begin Patch\n"
            "*** Update File: MOVE-ME.md\n*** Move to: MOVED.md\n@@\n"
            "-before move\n+after move\n"
            "*** Delete File: DELETE-ME.md\n*** End Patch"
        )
        assert mutate(transport, "workspace_apply_patch", {"project": project, "patch": patch}) == "written"
        assert mutate(transport, "bash", {"command": "printf denied > BASH-DENIED.md"}) == "denied"
        assert mutate(transport, "bash", {"command": "printf 'approved shell\\n' > BASH-APPROVED.md"}) == "written"


def check_scan(transport, project, project_name=None):
    code = (
        "const project = " + json.dumps(project) + ";"
        "const files = await find({project,pattern:'README.md'});"
        "if (!files.files.includes('README.md')) throw Error('missing README');"
        "const directory = await ls({});"
        "if (!directory.entries.some(e => e.name === 'README.md')) throw Error('missing directory entry');"
        "const result = await grep({path:'README.md',pattern:'.+'});"
        "if (!result.matches.length) throw Error('missing grep match');"
        "for (const name of ['ls','find','grep']) {"
        "  let refused = false;"
        "  const args = name === 'ls' ? {project:'foreign'} : {project:'foreign', pattern:'README.md'};"
        "  try { await tool_call({name,arguments:args}); } catch (_) { refused = true; }"
        "  if (!refused) throw Error('foreign Project admitted');"
        "}"
        "return true;"
    )
    assert json.loads(call_code(transport, code)) is True
    if project_name is not None:
        args = json.dumps({"project": project_name, "path": "./README.md/", "format": "raw"})
        page = json.loads(call_code(transport, "return await read(" + args + ");"))
        assert page["content"], page


def write(transport, project, path):
    return mutate(transport, "workspace_write_text",
                  {"project": project, "path": path, "text": "guarded\n"})


def call_code(transport, code):
    call_id = next(CALL_IDS)
    send({"method": transport["call"], "id": call_id, "params": {
        "sessionId": SESSION, "binding": transport["binding"],
        "name": "sakti_codemode", "arguments": {"code": code},
    }})
    reply = json.loads(sys.stdin.readline())
    assert reply["id"] == call_id and not reply["result"]["isError"], reply
    return reply["result"]["content"][0]["text"]


def mutate(transport, tool, args):
    code = (
        f"try {{ await {tool}(" + json.dumps(args) + "); return 'written'; } "
        "catch (error) { return String(error); }"
    )
    assert os.getcwd() == "/tmp/session"
    assert not os.path.exists(sys.argv[1]), "Host checkout leaked into sandbox"
    assert not os.path.exists("/etc/passwd")
    deadline = time.monotonic() + 22
    while time.monotonic() < deadline:
        result = call_code(transport, code)
        if "permission_denied" in result:
            return "denied"
        if "written" in result:
            return "written"
        assert "approval_required" in result, result
        time.sleep(0.25)
    raise RuntimeError("permission response timed out")


for line in sys.stdin:
    msg = json.loads(line)
    method = msg["method"]
    if method == "session/cancel":
        break
    if method == "session/prompt":
        prompt(msg["params"])
    result = {
        "initialize": {"protocolVersion": 1},
        "_auth/status": {"authenticated": True, "configError": None},
        "session/new": {"sessionId": SESSION},
        "session/prompt": {"stopReason": "end_turn"},
    }[method]
    send({"id": msg["id"], "result": result})
