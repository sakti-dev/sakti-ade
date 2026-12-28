"""Exercise Plan, Mission approval, Specify, Build, Verify and Merge over Iroh."""
import json
import os
import shutil
import sqlite3
import subprocess
import uuid
import sys
import time
from collections import Counter
from contextlib import ExitStack
from pathlib import Path
from tempfile import TemporaryDirectory

from projects_parity import (
    DB_FILE,
    RustHost,
    copy_store,
    delivery_activity,
    envelope,
    git,
    iroh_host,
    make_checkout,
    sqlite_snapshot,
)


def write_fixture_web_helper(workspace):
    helper = workspace / "toolkit-web-helper"
    helper.write_text(
        f"#!{sys.executable}\n"
        "import json, sys\n"
        "request = json.load(sys.stdin)\n"
        "assert request['url'] == 'https://example.test/report', request\n"
        "assert request['format'] == 'markdown', request\n"
        "assert 0 < request['timeout_ms'] <= 8000, request\n"
        "print(json.dumps({'ok': True, 'page': {'final_url': 'https://example.test/summary', "
        "'status': 200, 'content_type': 'text/html', 'format': 'markdown', "
        "'content': '\\u03b1' * 300, 'truncated': False, 'title': 'Fixture page'}}))\n"
    )
    helper.chmod(0o700)
    return str(helper)


def check_plan_to_delivery(probe, library, database, home, *, packaged=None, adopted_project=None,
                           agent_configuration=False, workspace_check=None, toolkits=False,
                           inspection=None, before_build=None):
    plan_request = "d1111111-1111-4111-8111-111111111111"
    proposal_request = "d2222222-2222-4222-8222-222222222222"
    approval_request = "d3333333-3333-4333-8333-333333333333"
    specify_request = "d4444444-4444-4444-8444-444444444444"
    build_request = "d5555555-5555-4555-8555-555555555555"
    merge_request = "d6666666-6666-4666-8666-666666666666"
    workspace = database.parent
    api = make_checkout(home, workspace / "api", "api baseline")
    desktop = make_checkout(home, workspace / "desktop", "desktop baseline")
    for checkout in (api, desktop):
        (checkout / "check.sh").write_text("test -f RESULT.md\n")
        git(home, "add", "check.sh", cwd=checkout)
        if workspace_check is not None or toolkits:
            script = (
                'test "$HOME" = /tmp && test "$PWD" = /workspace'
                ' && printf scoped > SCRIPT-PROOF.md && exec sleep 120'
                if toolkits else "echo fixture"
            )
            (checkout / "package.json").write_text(json.dumps({"scripts": {"dev": script}}) + "\n")
            git(home, "add", "package.json", cwd=checkout)
        if toolkits:
            symbol = "toolkit_api_marker" if checkout == api else "toolkit_desktop_marker"
            (checkout / "toolkit_sample.rs").write_text(f"pub fn {symbol}() {{}}\n")
            git(home, "add", "toolkit_sample.rs", cwd=checkout)
        git(home, "commit", "-qm", "add pinned check", cwd=checkout)
    api_base = git(home, "rev-parse", "HEAD", cwd=api)
    desktop_base = git(home, "rev-parse", "HEAD", cwd=desktop)

    # One fake ACP serves every stage. Specify and Worker turns carry the
    # managed tool transport. Verify can also have a read-only CodeDB binding.
    provider = workspace / "plan-to-delivery-acp"
    provider.write_text(
        f"#!{sys.executable}\n"
        + r'''
import json
import sys
import time
import traceback
from pathlib import Path

root = Path(__file__).parent

def log_provider_failure(kind, value, stack):
    with (root / "provider-errors.log").open("a") as handle:
        traceback.print_exception(kind, value, stack, file=handle)

sys.excepthook = log_provider_failure

def send(frame):
    print(json.dumps({"jsonrpc": "2.0", **frame}), flush=True)

def log(stage):
    with (root / "prompts.log").open("a") as handle:
        handle.write(stage + "\n")

model = None
for line in sys.stdin:
    msg = json.loads(line)
    if msg["method"] == "session/set_model":
        model = msg["params"]["modelId"]
        send({"id": msg["id"], "result": {"currentModelId": model}})
        continue
    if msg["method"] == "session/prompt":
        params = msg["params"]
        prompt = json.dumps(params)
        verifying = "Verify reviewer" in prompt
        transport = (params.get("_meta") or {}).get("saktiTools")
        if "Plan both Projects" in prompt or "Plan after changing default" in prompt:
            transport = None
        if model is not None:
            with (root / "models.log").open("a") as handle:
                stage = "verify" if verifying else ("delivery" if transport else "plan")
                handle.write(f"{stage}:{model}\n")
        if transport and not verifying:
            deliverable = next(
                (name for name in ("api-slice", "desktop-slice", "acceptance-slice")
                 if f"({name})" in prompt),
                None,
            )
            if (root / "toolkit-skill.json").exists() and "Inspect the completed Mission" not in prompt:
                if deliverable == "desktop-slice":
                    assert "approved workflow revision one" not in prompt, prompt
                else:
                    assert "approved workflow revision one" in prompt, prompt
            if deliverable is not None:
                log("worker:" + deliverable)
                projects = json.loads((root / "projects.json").read_text())
                if (root / "hold-workers").exists():
                    prompt_file = root / (deliverable + ".prompt")
                    pending_prompt = prompt_file.with_suffix(".tmp")
                    pending_prompt.write_text(prompt)
                    pending_prompt.replace(prompt_file)
                    deadline = time.monotonic() + 35
                    while not (root / "release-workers").exists():
                        assert time.monotonic() < deadline, "Worker gate was not released"
                        time.sleep(0.025)
                if deliverable != "acceptance-slice":
                    (root / deliverable).touch()
                    deadline = time.monotonic() + 8
                    while not ((root / "api-slice").exists() and (root / "desktop-slice").exists()):
                        assert time.monotonic() < deadline, "Workers did not overlap"
                        time.sleep(0.025)
                project = projects[1 if deliverable == "desktop-slice" else 0]
                toolkit_file = root / "toolkit-skill.json"
                if deliverable == "api-slice" and toolkit_file.exists():
                    skill_id = json.loads(toolkit_file.read_text())
                    denied = json.dumps({"action": "run", "project_id": projects[1],
                                         "script_id": projects[1] + ":dev"})
                    for number, source, denied_call in (
                        (50, "return await manage_script(" + denied + ");", True),
                        (51, "return await read_skill(" + json.dumps({"skill_id": skill_id}) + ");", False),
                        (52, "return await manage_script(" + json.dumps({
                            "action": "run", "project_id": project, "script_id": project + ":dev",
                        }) + ");", False),
                        (54, "return await tool_call({name:'script.manage',arguments:{action:'status'}});", False),
                        (55, "return await read_skill({});", False),
                        (56, "return await read_skill({name:'Fixture guidance'});", False),
                    ):
                        send({"method": transport["call"], "id": number, "params": {
                            "sessionId": "plan-to-delivery-fixture", "binding": transport["binding"],
                            "name": "sakti_codemode", "arguments": {"code": source, "timeout_ms": 120000},
                        }})
                        result = json.loads(sys.stdin.readline())
                        assert result["id"] == number and result["result"]["isError"] == denied_call, result
                        if number in (51, 56):
                            assert "original skill instructions" in json.dumps(result), result
                        if number == 55:
                            page = json.loads(result["result"]["content"][0]["text"])
                            assert page["skills"] == [{"name": "Fixture guidance", "description": "Local test guidance"}], page
                            assert page["next_offset"] is None, page
                    deadline = time.monotonic() + 8
                    probe_id = 200
                    while True:
                        source = (
                            "return await workspace_read_text("
                            + json.dumps({"project": project, "path": "SCRIPT-PROOF.md"}) + ");"
                        )
                        send({"method": transport["call"], "id": probe_id, "params": {
                            "sessionId": "plan-to-delivery-fixture", "binding": transport["binding"],
                            "name": "sakti_codemode", "arguments": {"code": source},
                        }})
                        result = json.loads(sys.stdin.readline())
                        assert result["id"] == probe_id, result
                        if not result["result"]["isError"]:
                            assert "scoped" in json.dumps(result), result
                            break
                        assert time.monotonic() < deadline, result
                        time.sleep(0.05)
                        probe_id += 1
                    (root / "toolkit-worker-ok").touch()
                    send({"method": transport["call"], "id": 53, "params": {
                        "sessionId": "plan-to-delivery-fixture", "binding": transport["binding"],
                        "name": "sakti_codemode", "arguments": {"code": "return true;", "timeout_ms": -1},
                    }})
                    invalid = json.loads(sys.stdin.readline())
                    assert invalid["id"] == 53 and invalid["error"]["code"] == -32602, invalid
                args = json.dumps({"project": project, "path": "RESULT.md", "text": deliverable + "\n"})
                code = ""
                if deliverable == "acceptance-slice":
                    code = (
                        'const prior = await workspace_read_text({project: ' + json.dumps(project)
                        + ', path: "RESULT.md"}); if (!prior.text.includes("api-slice")) throw Error("wrong base");'
                    )
                    args = json.dumps({"project": project, "path": "ACCEPTANCE.md", "text": "checked\n"})
                code += "await workspace_write_text(" + args + "); return {ok:true};"
                if deliverable == "api-slice" and toolkit_file.exists():
                    patch = "*** Begin Patch\n*** Add File: TOOLKIT.md\n+before\n*** End Patch"
                    edits = {"project": project, "path": "TOOLKIT.md",
                             "edits": [{"old_text": "before", "new_text": "after"}]}
                    code = (
                        "const found = await tool_search({query:'workspace.read_text'});"
                        "if (!found.tools.some(t => t.name === 'workspace.read_text')) throw Error('missing tool');"
                        "if (found.tools.some(t => t.name === 'specify.propose')) throw Error('foreign tool');"
                        "const readDocs = await tool_search({query:'read'});"
                        "const readDoc = readDocs.tools.find(t => t.name === 'read');"
                        "if (!readDoc?.inputSchema.required.includes('path')) throw Error('missing read schema');"
                        "const gitDocs = await tool_search({query:'git.status'});"
                        "const gitDoc = gitDocs.tools.find(t => t.name === 'git.status');"
                        "if (gitDoc?.binding !== 'git_status' || !gitDoc.inputSchema.required.includes('project')) "
                        "throw Error('missing Git schema or binding');"
                        "const scriptDocs = await tool_search({query:'script.manage'});"
                        "const scriptNamespace = scriptDocs.namespaces.find(n => n.name === 'script');"
                        "if (scriptNamespace?.summary !== 'Role-specific Host bindings.' || "
                        "scriptNamespace.guide !== 'Use the exact granted signatures.') "
                        "throw Error('missing script namespace metadata');"
                        "await tool_call({name:'workspace.read_text', arguments:"
                        + json.dumps({"project": project, "path": "README.md"}) + "});"
                        "let refused = false;"
                        "try { await tool_call({name:'specify.propose', arguments:{}}); }"
                        "catch (_) { refused = true; }"
                        "if (!refused) throw Error('ungranted tool');"
                        "const evidence = await git_status(" + json.dumps({"project": project}) + ");"
                        "if (evidence.head.length !== 40) throw Error('missing Git head');"
                        "let foreignGit = false;"
                        "try { await git_status(" + json.dumps({"project": projects[1]}) + "); }"
                        "catch (_) { foreignGit = true; }"
                        "if (!foreignGit) throw Error('foreign Git access');"
                        "const lines = await read({path:'README.md', offset:1, limit:1, format:'raw'});"
                        "if (lines.start_line !== 1 || !lines.content.includes('api baseline')) throw Error('read page');"
                        "const files = await find({pattern:'*.md'});"
                        "if (!files.files.includes('README.md')) throw Error('missing file');"
                        "const listing = await ls({});"
                        "if (!listing.entries.some(e => e.name === 'README.md')) throw Error('missing entry');"
                        "const named = await ls({project:" + (root / "project-names.json").read_text() + "[0]});"
                        "if (!named.entries.some(e => e.name === 'README.md')) throw Error('named Project scan');"
                        "const matches = await grep({pattern:'api baseline', literal:true});"
                        "if (!matches.matches.some(m => m.path === 'README.md')) throw Error('missing match');"
                        "const regex = await tool_call({name:'grep', arguments:{path:'README.md',pattern:'(?i:API) baseline'}});"
                        "if (regex.matches.length !== 1 || !regex.matches[0].text.includes('api baseline')) "
                        "throw Error('missing inline-flag match');"
                        "const commented = await grep({path:'README.md',pattern:'(?x)API # comment',ignore_case:true});"
                        "if (commented.matches.length !== 1) throw Error('missing commented Worker match');"
                        "let lookaround = false;"
                        "try { await grep({pattern:'(?!zzz)api',path:'README.md'}); }"
                        "catch (_) { lookaround = true; }"
                        "if (!lookaround) throw Error('unsupported lookaround accepted');"
                        "let foreignScan = false;"
                        "try { await ls(" + json.dumps({"project": projects[1]}) + "); }"
                        "catch (_) { foreignScan = true; }"
                        "if (!foreignScan) throw Error('foreign scan access');"
                        "await workspace_apply_patch(" + json.dumps({"project": project, "patch": patch}) + ");"
                        "await workspace_edit_text(" + json.dumps(edits) + ");" + code
                    )
                send({"method": transport["call"], "id": 42, "params": {
                    "sessionId": "plan-to-delivery-fixture", "binding": transport["binding"],
                    "name": "sakti_codemode", "arguments": {"code": code},
                }})
                reply = json.loads(sys.stdin.readline())
                assert reply["id"] == 42 and not reply["result"]["isError"], reply
                if toolkit_file.exists():
                    def hashline_call(call_id, source, *, refused=False):
                        send({"method": transport["call"], "id": call_id, "params": {
                            "sessionId": "plan-to-delivery-fixture", "binding": transport["binding"],
                            "name": "sakti_codemode", "arguments": {"code": source},
                        }})
                        answer = json.loads(sys.stdin.readline())
                        assert answer["id"] == call_id and answer["result"]["isError"] == refused, answer
                        body = answer["result"]["content"][0]["text"]
                        return body if refused else json.loads(body)

                if deliverable == "desktop-slice" and toolkit_file.exists():
                    selected_edit = {"project": project, "path": "CANONICAL.md", "oldText": "two", "newText": "TWO"}
                    result = hashline_call(65, (
                        "const created=await write({path:'CANONICAL.md',content:'one\\ntwo\\n'});"
                        "const changed=await edit(" + json.dumps(selected_edit) + ");"
                        "const updated=await write({path:'CANONICAL.md',content:'current\\n'});"
                        "return {created,changed,updated};"
                    ))
                    created, changed, updated = result["created"], result["changed"], result["updated"]
                    assert created == {"path": "CANONICAL.md", "bytes_written": 8, "created": True}, created
                    assert changed["first_changed_line"] == 2 and changed["edits_applied"] == 1, changed
                    assert "-two" in changed["diff"] and "+TWO" in changed["diff"], changed
                    assert updated == {"path": "CANONICAL.md", "bytes_written": 8, "created": False}, updated
                    web = hashline_call(81, (
                        "const doc = await tool_search({query:'web_fetch'});"
                        "if (!doc.tools.some(t => t.name === 'web_fetch' && t.inputSchema.required.includes('url')))"
                        "throw Error('missing web_fetch schema');"
                        "return await tool_call({name:'web_fetch',arguments:{url:'https://example.test/report',"
                        "format:'markdown',max_chars:256,timeout_ms:8000}});"
                    ))
                    assert web["url"] == "https://example.test/report", web
                    assert web["final_url"] == "https://example.test/summary", web
                    assert web["status"] == 200 and web["format"] == "markdown", web
                    assert web["content"] == "\u03b1" * 256 and web["truncated"], web
                    (root / "toolkit-web-overflow-id").write_text(web["overflow_id"])
                    recovery_path = "RECOVERY.md"
                    initial = "heading\ncontext before\nold target\ncontext after\nfooter\n"
                    later = "inserted\n" + initial
                    prior = hashline_call(68, (
                        "await write(" + json.dumps({"path": recovery_path, "content": initial}) + ");"
                        "const prior=await read({path:'RECOVERY.md'});"
                        "await write(" + json.dumps({"project": project, "path": recovery_path, "content": later}) + ");"
                        "return prior;"
                    ))
                    shifted = f"[RECOVERY.md#{prior['tag']}]\nPUT 3.=3:\n+recovered target"
                    recovered = hashline_call(71, "return await hashline_edit(" + json.dumps({"project": project, "input": shifted}) + ");")
                    assert recovered["first_changed_line"] == 4 and recovered["warnings"], recovered
                    identical = f"[RECOVERY.md#{recovered['tag']}]\nPUT 4.=4:\n+recovered target"
                    refusals = hashline_call(72, (
                        "const errors=[]; for (let i=0;i<3;i++) {"
                        "try { await hashline_edit({input:" + json.dumps(identical) + "}); }"
                        "catch (error) { errors.push(String(error)); } } return errors;"
                    ))
                    assert len(refusals) == 3, refusals
                    assert all("produced no change" in message for message in refusals[:2]), refusals
                    assert "3 times in a row" in refusals[2], refusals
                    seed_patch = (
                        "*** Begin Patch\n*** Add File: PATCH-SOURCE.md\n+a\n"
                        "*** Add File: PATCH-DELETE.md\n+retired\n*** End Patch"
                    )
                    added = hashline_call(75, "return await apply_patch(" + json.dumps({"project": "desktop", "input": seed_patch}) + ");")
                    assert added["added"] == ["PATCH-SOURCE.md", "PATCH-DELETE.md"], added
                    assert added["modified"] == added["deleted"] == [] and not added["truncated"], added
                    assert "--- /dev/null\n+++ PATCH-SOURCE.md\n" in added["diff"], added
                    mutate_patch = (
                        "*** Begin Patch\n*** Update File: PATCH-SOURCE.md\n*** Move to: PATCH-MOVED.md\n"
                        "@@\n-a\n+b\n+a\n+a\n*** Delete File: PATCH-DELETE.md\n*** End Patch"
                    )
                    modified = hashline_call(76, "return await apply_patch(" + json.dumps({"input": mutate_patch}) + ");")
                    assert modified["added"] == [] and modified["modified"] == ["PATCH-MOVED.md"], modified
                    assert modified["deleted"] == ["PATCH-DELETE.md"] and not modified["truncated"], modified
                    assert (
                        "--- PATCH-SOURCE.md\n+++ PATCH-MOVED.md\n@@ -1 +1,3 @@\n+b\n+a\n a\n"
                        in modified["diff"]
                    ), modified
                    partial = (
                        "*** Begin Patch\n*** Add File: PATCH-FIRST.md\n+kept\n"
                        "*** Update File: PATCH-MOVED.md\n@@\n-missing context\n+never written\n*** End Patch"
                    )
                    hashline_call(77, "return await apply_patch(" + json.dumps({"input": partial}) + ");", refused=True)
                    after_patch = hashline_call(78, (
                        "return {first:await read({path:'PATCH-FIRST.md',format:'raw'}),"
                        "moved:await read({path:'PATCH-MOVED.md',format:'raw'})};"
                    ))
                    resulting_file, moved = after_patch["first"], after_patch["moved"]
                    assert resulting_file["content"] == "kept", resulting_file
                    assert moved["content"] == "b\na\na", moved
                if deliverable == "api-slice" and toolkit_file.exists():
                    hashline_call(90, (
                        "await workspace_write_text({project:" + json.dumps(project) + ","
                        "path:'VERIFY-EVIDENCE.md',text:'disposable evidence line\\n'.repeat(115)});"
                        "return true;"
                    ))
                    # Group related tool calls so helper startup overhead does not consume the Worker turn.
                    pages = hashline_call(60, (
                        "return {raw:await read({path:'TOOLKIT.md',format:'raw'}),"
                        "anchored:await read({path:'TOOLKIT.md',format:'anchored'})};"
                    ))
                    raw, anchored = pages["raw"], pages["anchored"]
                    assert raw["content"] == "after" and "tag" not in raw, raw
                    tag = anchored["tag"]
                    assert len(tag) == 4 and all(ch in "0123456789ABCDEF" for ch in tag), anchored
                    assert anchored["anchored_content"] == f"[TOOLKIT.md#{tag}]\n1:after", anchored
                    invalid = f"[TOOLKIT.md#ZZZZ]\nPUT 1.=1:\n+invalid"
                    hashline_call(62, "return await hashline_edit({input:" + json.dumps(invalid) + "});", refused=True)
                    edit = f"[TOOLKIT.md#{tag}]\nPUT 1.=1:\n+anchored"
                    edited = hashline_call(63, "return await hashline_edit({input:" + json.dumps(edit) + "});")
                    assert edited["first_changed_line"] == 1 and edited["edits_applied"] == 1, edited
                    assert edited["tag"] != tag and "anchored" in edited["updated_excerpt"], edited
                    outdated = f"[TOOLKIT.md#{tag}]\nPUT 1.=1:\n+stale overwrite"
                    hashline_call(64, "return await hashline_edit({input:" + json.dumps(outdated) + "});", refused=True)
                    foreign = {"project": projects[1], "path": "FOREIGN.md", "content": "refused"}
                    hashline_call(80, "return await write(" + json.dumps(foreign) + ");", refused=True)
                    filtered = hashline_call(82, (
                        "const x = await bash({command:\"printf 'retained'\",pipe:'exit 9'});"
                        "const replay = await bash({id:x.output_id});"
                        "return {x,replay};"
                    ))
                    assert filtered["x"]["pipe_status"] == "failed", filtered
                    assert filtered["x"]["pipe_exit_code"] == 9, filtered
                    assert filtered["replay"]["output_id"] == filtered["x"]["output_id"], filtered
                    assert filtered["replay"]["output"] == "retained", filtered
                    stored = hashline_call(83, (
                        "if (load('wave-state') !== undefined) throw Error('unexpected initial value');"
                        "store('wave-state', {version:1, labels:['draft']});"
                        "store('temporary', 1); store('temporary', undefined);"
                        "return {state:load('wave-state'), deleted:load('temporary') === undefined};"
                    ))
                    assert stored == {"state": {"version": 1, "labels": ["draft"]}, "deleted": True}, stored
                    hashline_call(84, "store('wave-state', {version:2}); throw Error('discard me');", refused=True)
                    kept = hashline_call(85, "return load('wave-state');")
                    assert kept == {"version": 1, "labels": ["draft"]}, kept
                    (root / "toolkit-bash-id").write_text(filtered["x"]["output_id"])
                    send({"method": transport["call"], "id": 44, "params": {
                        "sessionId": "plan-to-delivery-fixture", "binding": transport["binding"],
                        "name": "sakti_codemode", "arguments": {"code": "return 'x'.repeat(48000);"},
                    }})
                    reply = json.loads(sys.stdin.readline())
                    assert reply["id"] == 44 and not reply["result"]["isError"], reply
                    overflow = json.loads(reply["result"]["content"][0]["text"])
                    assert overflow["total_bytes"] == 48002, overflow
                    (root / "toolkit-overflow-id").write_text(overflow["overflow_artifact_id"])
                if deliverable == "acceptance-slice" and toolkit_file.exists():
                    saved_id = json.dumps((root / "toolkit-bash-id").read_text())
                    send({"method": transport["call"], "id": 49, "params": {
                        "sessionId": "plan-to-delivery-fixture", "binding": transport["binding"],
                        "name": "sakti_codemode", "arguments": {
                            "code": "return await bash({id:" + saved_id + "});",
                        },
                    }})
                    refused = json.loads(sys.stdin.readline())
                    assert refused["id"] == 49 and refused["result"]["isError"], refused
                    assert "not_found" in json.dumps(refused), refused
                    send({"method": transport["call"], "id": 86, "params": {
                        "sessionId": "plan-to-delivery-fixture", "binding": transport["binding"],
                        "name": "sakti_codemode", "arguments": {
                            "code": "return {isolated:load('wave-state') === undefined};",
                        },
                    }})
                    answer = json.loads(sys.stdin.readline())
                    assert answer["id"] == 86 and not answer["result"]["isError"], answer
                    state = json.loads(answer["result"]["content"][0]["text"])
                    assert state == {"isolated": True}, state
                    (root / "toolkit-store-ok").touch()
                    send({"method": transport["call"], "id": 47, "params": {
                        "sessionId": "plan-to-delivery-fixture", "binding": transport["binding"],
                        "name": "sakti_codemode", "arguments": {"code": (
                            "const first = await bash({command:'printf hello',pipe:'wc -c'});"
                            "const second = await bash({command:'printf second'});"
                            "return {first,second};"
                        )},
                    }})
                    bash_reply = json.loads(sys.stdin.readline())
                    assert bash_reply["id"] == 47 and not bash_reply["result"]["isError"], bash_reply
                    bash_results = json.loads(bash_reply["result"]["content"][0]["text"])
                    first, second = bash_results["first"], bash_results["second"]
                    assert first["pipe_status"] == "completed" and first["output"].strip() == "5", first
                    assert second["output"] == "second" and second["command_status"] == "completed", second
                    assert first["output_id"] != second["output_id"], bash_results
                    saved_id = json.dumps(first["output_id"])
                    send({"method": transport["call"], "id": 48, "params": {
                        "sessionId": "plan-to-delivery-fixture", "binding": transport["binding"],
                        "name": "sakti_codemode", "arguments": {"code": (
                            "const original = await bash({id:" + saved_id + "});"
                            "const filtered = await bash({id:" + saved_id + ",pipe:'wc -c'});"
                            "let refused = false;"
                            "try { await bash({id:" + saved_id + ",cwd:'other'}); } catch (_) { refused = true; }"
                            "return {original,filtered,refused};"
                        )},
                    }})
                    replay = json.loads(sys.stdin.readline())
                    assert replay["id"] == 48 and not replay["result"]["isError"], replay
                    output = json.loads(replay["result"]["content"][0]["text"])
                    assert output["original"]["output"] == "hello", output
                    assert output["filtered"]["output"].strip() == "5", output
                    assert output["original"]["output_id"] == output["filtered"]["output_id"] == first["output_id"]
                    assert output["refused"], output
                    for call_id, selected, symbol, should_fail in (() if (root / "toolkit-no-codedb").exists() else (
                        (45, project, "toolkit_api_marker", False),
                        (46, projects[1], "toolkit_desktop_marker", True),
                    )):
                        args = json.dumps({"project": selected, "name": symbol})
                        send({"method": transport["call"], "id": call_id, "params": {
                            "sessionId": "plan-to-delivery-fixture", "binding": transport["binding"],
                            "name": "sakti_codemode", "arguments": {
                                "code": "return await tool_call({name:'codedb.symbol', arguments:" + args + "});",
                            },
                        }})
                        reply = json.loads(sys.stdin.readline())
                        assert reply["id"] == call_id and reply["result"]["isError"] == should_fail, reply
                        if should_fail:
                            assert "unknown_project" in json.dumps(reply), reply
                        else:
                            text = json.loads(reply["result"]["content"][0]["text"])["text"]
                            assert "toolkit_api_marker" in text and "toolkit_sample.rs" in text, text
                    sealed = hashline_call(87, (
                        "const report={report:'Checked the acceptance draft'};"
                        "const first=await worker_complete(report);"
                        "let refused=false;"
                        "try { await bash({command:'touch POST-CHECKPOINT.md'}); }"
                        "catch (error) { refused=String(error).includes('worker_grant_closed'); }"
                        "const replay=await worker_complete(report);"
                        "return {first,replay,refused};"
                    ))
                    assert sealed["first"]["recorded"] and sealed["replay"] == sealed["first"], sealed
                    assert sealed["refused"], sealed
                    (root / "toolkit-checkpoint-ok").touch()
            else:
                log("specify")
                scope = {"sessionId": "plan-to-delivery-fixture", "binding": transport["binding"]}
                send({"method": transport["list"], "id": "discover", "params": scope})
                discovery = json.loads(sys.stdin.readline())
                assert discovery["id"] == "discover", discovery
                assert discovery["result"]["tools"][0]["name"] == "sakti_codemode", discovery
                send({"method": transport["call"], "id": 43, "params": {
                    **scope, "name": "sakti_codemode", "arguments": {
                        "code": Path(__file__).with_suffix(".js").read_text(),
                    },
                }})
                reply = json.loads(sys.stdin.readline())
                assert reply["id"] == 43 and not reply["result"]["isError"], reply
                result = json.loads(reply["result"]["content"][0]["text"])
                if "Inspect the completed Mission" in prompt:
                    (root / "toolkit-leader-web-result.json").write_text(json.dumps(result))
                    assert result["verified"] is True, result
                else:
                    assert result == {"verified": True}, reply
                send({"method": "session/update", "params": {
                    "sessionId": "plan-to-delivery-fixture", "update": {
                        "sessionUpdate": "agent_message_chunk",
                        "content": {"type": "text", "text": "Spec proposed"},
                    },
                }})
        elif verifying:
            text_only = (root / "verify-text-only").exists()
            if (root / "toolkit-skill.json").exists() and not text_only:
                assert "approved workflow revision one" in prompt, prompt
                assert "updated workflow revision" not in prompt, prompt
                if transport:
                    projects = json.loads((root / "projects.json").read_text())
                    have_codedb = not (root / "toolkit-no-codedb").exists()
                    for call_id, project, symbol in (() if not have_codedb else (
                        (61, projects[0], "toolkit_api_marker"),
                        (62, projects[1], "toolkit_desktop_marker"),
                    )):
                        args = json.dumps({"project": project, "name": symbol})
                        send({"method": transport["call"], "id": call_id, "params": {
                            "sessionId": "plan-to-delivery-fixture", "binding": transport["binding"],
                            "name": "sakti_codemode", "arguments": {
                                "code": "return await tool_call({name:'codedb.symbol', arguments:" + args + "});",
                            },
                        }})
                        reply = json.loads(sys.stdin.readline())
                        assert reply["id"] == call_id and not reply["result"]["isError"], reply
                        result = json.loads(reply["result"]["content"][0]["text"])
                        assert symbol in result["text"], result
                    scan_code = (
                        "const project = " + json.dumps(projects[0]) + ";"
                        "const submit = () => tool_call({name:'verify.submit_verdict',"
                        "arguments:{verdict:'passed',summary:'Both Projects meet the specification.'}});"
                        "const skills = await tool_call({name:'skill.list',arguments:{}});"
                        "if (!skills.skills.some(s => s.name === 'Fixture guidance')) throw Error('skill not listed');"
                        "const guidance = await tool_call({name:'skill.read',arguments:{name:'Fixture guidance'}});"
                        "if (!guidance.content.includes('updated skill instructions')) throw Error('wrong current skill');"
                        + ("" if have_codedb else
                           "let zeroDenied = false;"
                           "try { await ls({project,limit:0}); } catch (_) { zeroDenied = true; }"
                           "if (!zeroDenied) throw Error('zero-page evidence admitted');"
                           "if ((await submit()).reason !== 'Inspect a pinned Project first')"
                           " throw Error('missing evidence gate');")
                        + "const page = await read({project,path:'RESULT.md',format:'raw'});"
                        "if (!page.content.includes('api-slice') || page.tag) throw Error('wrong candidate read');"
                        "if (!(await submit()).submitted) throw Error('pinned scan or indexed evidence refused');"
                        "const docs = await tool_search({query:'verify'});"
                        "if (!docs.tools.some(t => t.name === 'verify.commit' && t.outputSchema.properties.oid)"
                        " || !docs.tools.some(t => t.name === 'verify.diff' && t.inputSchema.properties.path))"
                        " throw Error('missing pinned evidence declarations');"
                        "const commit = await tool_call({name:'verify.commit',arguments:{project}});"
                        "const diff = await tool_call({name:'verify.diff',arguments:{project,path:'RESULT.md'}});"
                        "if (commit.project_id !== project || commit.oid !== diff.head_commit"
                        " || diff.base_commit === diff.head_commit || !commit.changed_files.includes('RESULT.md')"
                        " || !diff.diff.includes('+api-slice')) throw Error('wrong pinned evidence');"
                        "let deniedEvidence = false;"
                        "try { await tool_call({name:'verify.commit',arguments:{project:'foreign'}}); }"
                        "catch (_) { deniedEvidence = true; }"
                        "if (!deniedEvidence) throw Error('foreign evidence admitted');"
                        "const list = await ls({project});"
                        "if (!list.entries.some(e => e.name === 'RESULT.md')) throw Error('missing candidate entry');"
                        "const found = await find({project,pattern:'RESULT.md'});"
                        "if (!found.files.includes('RESULT.md')) throw Error('missing candidate file');"
                        "const hit = await grep({project,path:'toolkit_sample.rs',pattern:'toolkit_api_marker'});"
                        "if (hit.matches.length !== 1) throw Error('missing candidate match');"
                        "const commented = await grep({project,path:'toolkit_sample.rs',"
                        "pattern:'(?x)TOOLKIT_API_MARKER # comment',ignore_case:true});"
                        "if (commented.matches.length !== 1) throw Error('missing commented Verify match');"
                        "let webDenied = false;"
                        "try { await tool_call({name:'web_fetch',arguments:{url:'https://example.test/report'}}); }"
                        "catch (_) { webDenied = true; }"
                        "if (!webDenied) throw Error('Verify admitted web fetch');"
                        "let foreign = false;"
                        "try { await read({project:'foreign',path:'RESULT.md'}); } catch (_) { foreign = true; }"
                        "if (!foreign) throw Error('foreign project admitted');"
                        "let ambiguous = false;"
                        "try { await read({path:'RESULT.md'}); } catch (_) { ambiguous = true; }"
                        "if (!ambiguous) throw Error('ambiguous project admitted');"
                        "const writes = await tool_search({query:'write'});"
                        "if (writes.tools.length) throw Error('write exposed during Verify');"
                        "const codedb = await tool_search({query:'codedb.symbol'});"
                        "if ((codedb.tools.length > 0) !== " + json.dumps(have_codedb) + ")"
                        "throw Error('CodeDB grant does not match scanner availability');"
                        "return true;"
                    )
                    send({"method": transport["call"], "id": 63, "params": {
                        "sessionId": "plan-to-delivery-fixture", "binding": transport["binding"],
                        "name": "sakti_codemode", "arguments": {"code": scan_code},
                    }})
                    reply = json.loads(sys.stdin.readline())
                    assert reply["id"] == 63 and not reply["result"]["isError"], reply
                    assert json.loads(reply["result"]["content"][0]["text"]) is True, reply
                    (root / "toolkit-verify-scan-ok").touch()
                    if have_codedb:
                        (root / "toolkit-verify-codedb-ok").touch()
            if transport and not text_only:
                project = json.loads((root / "projects.json").read_text())[0]
                verdict = {"verdict": "passed", "summary": "Both Projects meet the specification."}
                code = (
                    "const args = " + json.dumps(verdict) + ";"
                    "const submit = () => tool_call({name:'verify.submit_verdict',arguments:args});"
                    "await tool_call({name:'verify.commit',arguments:{project:" + json.dumps(project) + "}});"
                    + ("" if (root / "toolkit-skill.json").exists() else
                       "if (!(await submit()).submitted) throw Error('verdict refused');")
                    + "if ((await submit()).reason !== 'Verdict already submitted') throw Error('duplicate verdict admitted');"
                    "return true;"
                )
                send({"method": transport["call"], "id": 64, "params": {
                    "sessionId": "plan-to-delivery-fixture", "binding": transport["binding"],
                    "name": "sakti_codemode", "arguments": {"code": code},
                }})
                reply = json.loads(sys.stdin.readline())
                assert reply["id"] == 64 and not reply["result"]["isError"], reply
                if (root / "toolkit-no-codedb").exists():
                    diff_call = (
                        "const diff = (path) => tool_call({name:'verify.diff',"
                        "arguments:{project:" + json.dumps(project) + ",path}});"
                    )
                    for call_id, checks in (
                        (91, "const result = await diff('VERIFY-EVIDENCE.md');"
                             "if (result.truncated || result.diff.length < 3100 || result.diff.length >= 3200)"
                             " throw Error('expected a large pinned diff');"),
                        (92, "for (let i = 0; i < 14; i++) await diff('VERIFY-EVIDENCE.md');"),
                        (93, "let refused = false;"
                             "try { await diff('VERIFY-EVIDENCE.md'); }"
                             "catch (error) { refused = String(error).includes('evidence_budget_exhausted'); }"
                             "if (!refused) throw Error('expected turn budget refusal');"
                             "const small = await diff('RESULT.md');"
                             "if (!small.diff.includes('+api-slice')) throw Error('refused call debited budget');"),
                    ):
                        send({"method": transport["call"], "id": call_id, "params": {
                            "sessionId": "plan-to-delivery-fixture", "binding": transport["binding"],
                            "name": "sakti_codemode", "arguments": {"code": diff_call + checks + "return true;"},
                        }})
                        result = json.loads(sys.stdin.readline())
                        assert result["id"] == call_id and not result["result"]["isError"], result
            log("verify")
            with (root / "review-prompt").open("a") as handle:
                handle.write(prompt + "\n")
            send({"method": "session/update", "params": {
                "sessionId": "plan-to-delivery-fixture", "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": {"type": "text", "text": '{"verdict":"passed","summary":"Both Projects meet the specification."}'},
                },
            }})
        else:
            log("plan")
            if (root / "toolkit-skill.json").exists():
                assert "approved workflow revision one" in prompt, prompt
            send({"method": "session/update", "params": {
                "sessionId": "plan-to-delivery-fixture", "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": {"type": "text", "text": "Plan covers both Projects."},
                },
            }})
    result = {
        "initialize": {"protocolVersion": 1},
        "_auth/status": {"authenticated": True, "configError": None},
        "session/new": {"sessionId": "plan-to-delivery-fixture"},
        "session/prompt": {"stopReason": "end_turn"},
    }[msg["method"]]
    send({"id": msg["id"], "result": result})
'''
    )
    provider.chmod(0o700)
    env = {
        "SAKTI_BLOOD_PLAN_DB": str(database),
        "SAKTI_BLOOD_SPECIFY": "1",
        "SAKTI_BLOOD_BUILD": "1",
        "SAKTI_BLOOD_MULTI_PROJECT": "1",
        "SAKTI_BLOOD_VERIFY": "1",
        "SAKTI_BLOOD_DATA_DIR": str(workspace),
        "SAKTI_BLOOD_VIBE_BIN": str(provider),
        "SAKTI_BLOOD_VIBE_CWD": str(workspace),
        "SAKTI_BLOOD_CODEMODE_HELPER": str(library.with_name("sakti-psychoscript-helper")),
    }

    if toolkits:
        (workspace / "verify-text-only").touch()
        if not os.environ.get("SAKTI_CODEDB_BIN"):
            (workspace / "toolkit-no-codedb").touch()
        env["SAKTI_BLOOD_WEB_FETCH_HELPER"] = write_fixture_web_helper(workspace)

    def payload(method, path, body=None):
        return json.dumps(envelope(method, path, body)).encode()

    def expect(reply, status):
        assert reply["status"] == status, reply
        return reply["body"]

    def wait_for(call, route, phases, timeout=45):
        deadline = time.monotonic() + timeout
        while True:
            snapshot = expect(call(payload("GET", route)), 200)
            if snapshot and snapshot["phase"] in phases:
                return snapshot
            if time.monotonic() >= deadline:
                log = workspace / "provider-errors.log"
                provider_errors = log.read_text() if log.exists() else ""
                raise AssertionError((
                    route, snapshot, expect(call(payload("GET", f"{prefix}/work-slices")), 200),
                    provider_errors,
                ))
            time.sleep(0.05)

    def prompt_counts():
        log = workspace / "prompts.log"
        return Counter(log.read_text().splitlines()) if log.exists() else Counter()

    document = "# Plan to delivery\n\nImplement the reviewed change across both Projects.\n"
    mission = None
    with iroh_host(probe, library, database, plan_env=env, packaged=packaged) as (call, startup):
        endpoint_id = startup["endpoint_id"]
        if packaged is not None:
            contender = subprocess.run(
                [packaged, "--data-dir", database.parent],
                capture_output=True, text=True, timeout=10,
            )
            assert contender.returncode != 0 and "exclusively lock" in contender.stderr, contender
            existing = expect(call(payload("GET", "/v1/projects")), 200)["projects"]
            assert [project["project_id"] for project in existing] == (
                [adopted_project] if adopted_project else []
            ), existing

        projects = [
            expect(call(payload("POST", "/v1/projects", {"path": str(path)})), 201)
            for path in (api, desktop)
        ]
        ids = [project["project_id"] for project in projects]
        assert len(set(ids)) == 2, ids
        (workspace / "projects.json").write_text(json.dumps(ids))
        (workspace / "project-names.json").write_text(json.dumps([project["name"] for project in projects]))

        if toolkits:
            skill_id = str(uuid.uuid4())
            skill_route = "/v1/skills/managed"
            skill_publish = {
                "request_id": str(uuid.uuid4()), "skill_id": skill_id, "expected_revision": 0,
                "name": "Fixture guidance", "description": "Local test guidance",
                "markdown": "original skill instructions", "roles": ["worker"], "project_ids": [ids[0]],
            }
            skill = expect(call(payload("POST", skill_route, skill_publish)), 200)
            assert skill["revision"] == 1 and not skill["enabled"], skill
            enable = {"request_id": str(uuid.uuid4()), "skill_id": skill_id,
                      "expected_revision": 1, "enabled": True}
            expect(call(payload("PUT", f"{skill_route}/{skill_id}", enable)), 200)
            workflow_id = str(uuid.uuid4())
            workflow = {
                **skill_publish, "request_id": str(uuid.uuid4()), "skill_id": workflow_id,
                "name": "Workflow fixture", "markdown": "approved workflow revision one",
                "roles": ["plan"], "project_ids": [],
            }
            expect(call(payload("POST", skill_route, workflow)), 200)
            # Seed the approval boundary independently of the onboarding E2E.
            with sqlite3.connect(database) as db:
                db.execute(
                    "INSERT INTO blood_project_workflow_approvals(project_id, approval_key) VALUES (?, ?)",
                    (ids[0], "workflow-fixture"),
                )
                db.executemany(
                    "INSERT INTO blood_project_workflow_items "
                    "(project_id, role, position, skill_id, revision, name) VALUES (?, ?, 0, ?, 1, ?)",
                    [(ids[0], role, workflow_id, workflow["name"])
                     for role in ("plan", "specify", "worker", "verify")],
                )
            expect(call(payload("POST", skill_route, {
                **workflow, "request_id": str(uuid.uuid4()), "expected_revision": 1,
                "markdown": "updated workflow revision",
            })), 200)
            (workspace / "toolkit-skill.json").write_text(json.dumps(skill_id))

        if agent_configuration:
            catalog = expect(call(payload("GET", "/v1/agents")), 200)
            assert any(agent["agent_id"] == "vibe" and agent["availability"] == "available"
                       for agent in catalog["agents"]), catalog
            profiles = []
            for model in ("fixture-primary", "fixture-review"):
                model_preferences = expect(call(payload("GET", "/v1/agents/vibe/model-preferences")), 200)
                model_preferences["custom"].append(model)
                expect(call(payload("PUT", "/v1/agents/vibe/model-preferences", model_preferences)), 200)
                profile_request = {
                    "request_id": str(uuid.uuid4()), "name": model,
                    "selection": {"agent_id": "vibe", "model": model, "options": {}},
                }
                profile = expect(call(payload("POST", "/v1/agent-profiles", profile_request)), 201)
                assert expect(call(payload("POST", "/v1/agent-profiles", profile_request)), 200) == profile
                profiles.append({"configuration": profile["selection"], "profile_id": profile["profile_id"]})
            primary, reviewer = profiles
            prefs_route = "/v1/agent-preferences"
            prefs = expect(call(payload("GET", prefs_route)), 200)
            preference_update = {
                "request_id": str(uuid.uuid4()), "expected_revision": prefs["revision"],
                "default_selection": primary, "pinned_agent_ids": [],
                "plan_selection": primary, "verify_selection": reviewer,
            }
            prefs = expect(call(payload("PUT", prefs_route, preference_update)), 200)
            expect(call(payload("PUT", prefs_route, {
                **preference_update, "request_id": str(uuid.uuid4()),
            })), 409)
            expect(call(payload("POST", "/v1/plan/turns", {
                "request_id": str(uuid.uuid4()), "text": "Profile mismatch", "project_ids": ids,
                "agent_selection": {**primary, "profile_id": reviewer["profile_id"]},
            })), 422)

        # Plan turn scoped to both registered Projects.
        plan_body = {
            "request_id": plan_request,
            "text": "Plan both Projects",
            "project_ids": ids,
        }
        with delivery_activity(probe, startup) as receive:
            accepted = call(payload("POST", "/v1/plan/turns", plan_body))
            assert accepted["status"] == 202, accepted
            started = receive()
            assert started["event"]["type"] == "turn_started", started
            delta = receive()
            assert delta["event"] == {"type": "text_delta", "delta": "Plan covers both Projects."}
            terminal = receive()
            assert terminal["event"]["status"] == "completed", terminal
        saved_plan = expect(call(payload("GET", "/v1/plan")), 200)
        plan_turn = next(turn for turn in saved_plan["turns"] if turn["request_id"] == plan_request)
        assert plan_turn["status"] == "completed", plan_turn
        assert plan_turn["assistant_text"] == "Plan covers both Projects.", plan_turn
        assert sorted(entry["project_id"] for entry in plan_turn["project_scope"]) == sorted(ids), plan_turn

        # Propose a Mission from that completed Plan turn and approve revision 1.
        proposal_body = {
            "request_id": proposal_request,
            "plan_request_id": plan_request,
            "title": "Plan to delivery",
            "markdown": document,
            "project_ids": ids,
        }
        proposal = expect(call(payload("POST", "/v1/mission-proposals", proposal_body)), 202)
        canonical_ids = sorted(ids)
        bases = dict(zip(ids, (api_base, desktop_base)))
        assert proposal["revision"] == 1, proposal
        assert proposal["draft"] == {**proposal_body, "project_ids": canonical_ids}, proposal
        assert uuid_text(proposal["proposal_id"]), proposal
        if packaged is not None:
            assert startup["endpoint_id"] == endpoint_id, startup
            with delivery_activity(probe, startup, terminal["seq"] - 1) as receive:
                assert receive() == terminal
        assert expect(call(payload("GET", f"/v1/mission-proposals/{proposal['proposal_id']}")), 200) == proposal
        assert expect(call(payload("POST", "/v1/mission-proposals", proposal_body)), 200) == proposal
        changed_proposal = payload("POST", "/v1/mission-proposals", {**proposal_body, "title": "Changed title"})
        assert expect(call(changed_proposal), 409) == {"code": "request_id_conflict"}

        approval_body = {"request_id": approval_request, "revision": 1}
        approve_route = f"/v1/mission-proposals/{proposal['proposal_id']}/approve"
        mission = expect(call(payload("POST", approve_route, approval_body)), 202)
        assert mission["proposal_id"] == proposal["proposal_id"], mission
        assert mission["revision"] == 1 and mission["project_ids"] == canonical_ids, mission
        assert uuid_text(mission["mission_id"]), mission
        # Approval creates no Specify revision or Build.
        assert expect(call(payload("GET", f"/v1/missions/{mission['mission_id']}/specification")), 200)["current"] is None
        assert expect(call(payload("POST", approve_route, approval_body)), 200) == mission
        stale_approval = payload("POST", approve_route, {**approval_body, "request_id": "d7777777-7777-4777-8777-777777777777", "revision": 2})
        assert expect(call(stale_approval), 409) == {"code": "stale_revision"}

        # Specify turn: fake ACP reads both mounts and proposes the DAG + check.
        prefix = f"/v1/missions/{mission['mission_id']}"
        specify_web = """
const web = await web_fetch({url: "https://example.test/report", max_chars: 256, timeout_ms: 8000});
if (!web.truncated || !web.overflow_id) throw Error("missing Specify web overflow");
""" if toolkits else ""
        provider.with_suffix(".js").write_text(
            f"""
const api = {json.dumps(ids[0])};
const desktop = {json.dumps(ids[1])};
const a = await workspace_read_text({{project: api, path: "README.md"}});
if (!a.text.includes("api baseline")) throw Error("wrong api base");
const d = await workspace_read_text({{project: desktop, path: "README.md"}});
if (!d.text.includes("desktop baseline")) throw Error("wrong desktop base");
let outside = false;
try {{
    await workspace_read_text({{project: "d8888888-8888-4888-8888-888888888888", path: "README.md"}});
}} catch (error) {{ outside = String(error).includes("unknown_project"); }}
if (!outside) throw Error("ungranted Project was not refused");
{specify_web}
const proposalDocs = await tool_search({{query: "specify.propose"}});
const proposalDoc = proposalDocs.tools.find(tool => tool.name === "specify.propose");
if (!proposalDoc?.summary.includes("Stage one specification revision")
    || proposalDoc.namespace !== "specify"
    || !proposalDoc.inputSchema.properties.deliverables.items.required.includes("reference_ids")
    || !proposalDoc.inputSchema.properties.verification_check.required.includes("script")) {{
    throw Error("missing Specify proposal declaration");
}}
const markdown = {json.dumps(document)};
await workspace_write_text({{project: api, path: "SPEC.md", text: markdown}});
const proposal = await specify_propose({{
    markdown,
    projects: [api, desktop],
    deliverables: [
        {{id: "api-slice", title: "API", project_id: api, requires: [], reference_ids: []}},
        {{id: "desktop-slice", title: "Desktop", project_id: desktop, requires: [], reference_ids: []}},
        {{id: "acceptance-slice", title: "Acceptance", project_id: api,
          requires: ["api-slice", "desktop-slice"], reference_ids: []}},
    ],
    verification_check: {{script: "check.sh", source: "pinned_base"}},
}});
if (proposal.revision !== 1) throw Error("unexpected revision");
return {{verified: true}};
"""
        )
        specify_turn = {
            "request_id": specify_request,
            "text": "Write the specification",
        }
        with delivery_activity(probe, startup, scope="specify", conversation=mission["mission_id"]) as receive:
            accepted = call(payload("POST", f"{prefix}/turns", specify_turn))
            assert accepted["status"] == 202, accepted
            started = receive()
            assert started["event"]["type"] == "turn_started", started
            delta = receive()
            assert delta["event"] == {"type": "text_delta", "delta": "Spec proposed"}, delta
            specify_terminal = receive()
            assert specify_terminal["event"]["status"] == "completed", specify_terminal
        durable_turn = expect(call(payload("POST", f"{prefix}/turns", specify_turn)), 200)
        assert durable_turn["request_id"] == specify_request and durable_turn["status"] == "completed", durable_turn
        assert durable_turn["assistant_text"] == "Spec proposed", durable_turn
        specification = expect(call(payload("GET", f"{prefix}/specification")), 200)
        review = specification["current"]
        assert review["revision"] == 1 and not review["confirmed"], review
        proposed = review["proposal"]
        assert proposed["markdown"] == document, proposed
        assert proposed["projects"] == canonical_ids, proposed
        assert [item["id"] for item in proposed["deliverables"]] == [
            "api-slice", "desktop-slice", "acceptance-slice",
        ], proposed
        assert proposed["deliverables"][2]["requires"] == ["api-slice", "desktop-slice"], proposed
        check = proposed["verification_check"]
        assert check["script"] == "check.sh" and check.get("source", "pinned_base") == "pinned_base", proposed

    # Restart before confirming. Exact replay survives restart; stale revisions do not.
    with iroh_host(probe, library, database, plan_env=env, packaged=packaged) as (call, startup):
        if packaged is not None:
            assert startup["endpoint_id"] == endpoint_id, startup
            with delivery_activity(probe, startup, terminal["seq"] - 1) as receive:
                assert receive() == terminal
        assert expect(call(payload("GET", f"/v1/mission-proposals/{proposal['proposal_id']}")), 200) == proposal
        assert expect(call(payload("POST", "/v1/mission-proposals", proposal_body)), 200) == proposal
        assert expect(call(payload("POST", approve_route, approval_body)), 200) == mission
        assert expect(call(payload("GET", f"{prefix}/specification")), 200) == specification
        assert expect(call(payload("POST", f"{prefix}/turns", specify_turn)), 200) == durable_turn

        approval_route = f"{prefix}/specification/approval"
        stale = payload("POST", approval_route, {"revision": 2})
        assert expect(call(stale), 409) == {"code": "stale_revision"}
        confirm = payload("POST", approval_route, {"revision": 1})
        approved = expect(call(confirm), 200)
        assert approved["confirmed"] and approved["revision"] == 1, approved
        assert expect(call(confirm), 200) == approved
        assert expect(call(payload("GET", f"{prefix}/specification")), 200)["approved_revision"] == 1

        if before_build is not None:
            before_build(call, mission, approved, bases)

        # Existing multi-Project Build, Verify and Merge routes through Done.
        build_body = {"request_id": build_request, "revision": 1}
        if agent_configuration or toolkits:
            (workspace / "hold-workers").touch()
        graph = expect(call(payload("POST", f"{prefix}/build", build_body)), 202)
        if agent_configuration:
            prefs = expect(call(payload("PUT", prefs_route, {
                **preference_update, "request_id": str(uuid.uuid4()),
                "expected_revision": prefs["revision"],
                "default_selection": reviewer, "plan_selection": reviewer, "verify_selection": primary,
            })), 200)
            (workspace / "release-workers").touch()
        if toolkits:
            deadline = time.monotonic() + 30
            api_prompt = workspace / "api-slice.prompt"
            desktop_prompt = workspace / "desktop-slice.prompt"
            while not (api_prompt.exists() and desktop_prompt.exists()):
                if time.monotonic() >= deadline:
                    provider_log = workspace / "provider-errors.log"
                    raise AssertionError((
                        "Workers never received their prompts",
                        call(payload("GET", f"{prefix}/work-slices")),
                        provider_log.read_text() if provider_log.exists() else "",
                    ))
                time.sleep(0.03)
            assert skill_id in api_prompt.read_text()
            assert "original skill instructions" not in api_prompt.read_text()
            assert skill_id not in desktop_prompt.read_text()
            updated = expect(call(payload("POST", skill_route, {
                **skill_publish, "request_id": str(uuid.uuid4()), "expected_revision": 1,
                "markdown": "updated skill instructions",
            })), 200)
            assert updated["revision"] == 2, updated
            (workspace / "release-workers").touch()
        assert graph["mission_id"] == mission["mission_id"] and graph["revision"] == 1, graph
        assert [project["project_id"] for project in graph["projects"]] == canonical_ids, graph
        assert [project["base_commit"] for project in graph["projects"]] == [bases[pid] for pid in canonical_ids], graph
        assert expect(call(payload("POST", f"{prefix}/build", build_body)), 200) == graph
        assert expect(call(payload("POST", f"{prefix}/build", {"request_id": "d9999999-9999-4999-8999-999999999999", "revision": 2})), 409) == {"code": "stale_state"}

        # The toolkit scenario drives multiple scripts and a dependent Worker
        # before starting the reviewer. This wait covers the whole pipeline.
        verified = wait_for(
            call, f"{prefix}/verify", {"in_review", "verify_blocked", "changes_requested"},
            timeout=100 if toolkits else 45,
        )
        provider_log = workspace / "provider-errors.log"
        if toolkits:
            assert verified["phase"] == "verify_blocked", verified
            assert verified["review"]["verdict"]["blocked"]["code"] == "invalid_response", (
                verified, provider_log.read_text() if provider_log.exists() else "",
            )
            assert "verdict_receipt" not in verified["review"], verified
            (workspace / "verify-text-only").unlink()
            expect(call(payload("POST", f"{prefix}/verify/retry", {})), 202)
            verified = wait_for(
                call, f"{prefix}/verify", {"in_review", "verify_blocked", "changes_requested"},
                timeout=45,
            )
        assert verified["phase"] == "in_review", (verified, provider_log.read_text() if provider_log.exists() else "")
        review_view = verified["review"]
        assert review_view["verdict_receipt"] == {
            "verdict": "passed", "summary": "Both Projects meet the specification.",
        }, review_view
        assert [pin["project"]["project_id"] for pin in review_view["projects"]] == canonical_ids
        slices = expect(call(payload("GET", f"{prefix}/work-slices")), 200)
        assert [item["slice"]["state"] for item in slices] == ["integrated"] * 3, slices
        assert slices[2]["base_commit"] == slices[0]["integrated_commit"], slices
        with delivery_activity(probe, startup, scope="worker", conversation=graph["build_id"]) as receive:
            events = [receive() for _ in range(6)]
        assert [event["seq"] for event in events] == list(range(1, 7)), events
        assert [event["event"]["type"] for event in events[:2]] == ["turn_started", "turn_started"], events
        assert events[4]["turn_id"] == slices[2]["slice"]["attempt_id"], events
        assert events[5]["turn_id"] == events[4]["turn_id"], events
        assert git(home, "rev-parse", "HEAD", cwd=api) == api_base
        assert git(home, "rev-parse", "HEAD", cwd=desktop) == desktop_base

        merge_body = {"request_id": merge_request, "review_id": review_view["review_id"]}
        assert expect(call(payload("POST", f"{prefix}/merge", merge_body)), 202) == {"request_id": merge_request}
        done = wait_for(call, f"{prefix}/merge", {"blocked", "stale", "done"})
        assert done["phase"] == "done" and [item["project_id"] for item in done["merged"]] == canonical_ids, done
        assert expect(call(payload("GET", f"{prefix}/verify")), 200)["phase"] == "done"
        assert expect(call(payload("GET", f"{prefix}/merge")), 200) == done
        assert (api / "RESULT.md").read_text() == "api-slice\n"
        assert (api / "ACCEPTANCE.md").read_text() == "checked\n"
        assert (desktop / "RESULT.md").read_text() == "desktop-slice\n"
        assert not (api / "SPEC.md").exists()
        prompts_before_replay = prompt_counts()
        review_count = 2 if toolkits else 1
        assert prompts_before_replay == Counter({
            "plan": 1, "specify": 1, "verify": review_count,
            "worker:api-slice": 1, "worker:desktop-slice": 1, "worker:acceptance-slice": 1,
        }), prompts_before_replay
        if agent_configuration:
            models = Counter((workspace / "models.log").read_text().splitlines())
            assert models == {"plan:fixture-primary": 1, "delivery:fixture-primary": 4,
                              "verify:fixture-review": review_count}, models
        review_prompts = (workspace / "review-prompt").read_text().splitlines()
        assert len(review_prompts) == review_count and all(
            "api-slice" in prompt and "desktop-slice" in prompt for prompt in review_prompts
        ), review_prompts

    # Model a receipt left by a process that exited before its helper settled.
    interrupted_script = str(uuid.uuid4())
    if toolkits:
        with sqlite3.connect(database) as db:
            db.execute(
                "INSERT INTO codemode_runs (script_id,scope,conversation_id,turn_id,ordinal,code,line_count,status,started_ms)"
                " VALUES (?,?,?,?,?,?,?,?,?)",
                (interrupted_script, "worker", str(uuid.uuid4()), str(uuid.uuid4()), 1,
                 "return 1;", 1, "running", 1),
            )

    # Replay every durable write after another restart without extra work or receipts.
    with iroh_host(probe, library, database, plan_env=env, packaged=packaged) as (call, startup):
        if packaged is not None:
            assert startup["endpoint_id"] == endpoint_id, startup
            with delivery_activity(probe, startup, terminal["seq"] - 1) as receive:
                assert receive() == terminal
        assert expect(call(payload("GET", f"/v1/mission-proposals/{proposal['proposal_id']}")), 200) == proposal
        assert expect(call(payload("GET", f"{prefix}/specification")), 200)["current"] == approved
        reopened_review = expect(call(payload("GET", f"{prefix}/verify")), 200)
        assert reopened_review["phase"] == "done"
        assert reopened_review["review"]["verdict_receipt"] == review_view["verdict_receipt"]
        assert expect(call(payload("GET", f"{prefix}/merge")), 200) == done
        assert expect(call(payload("GET", f"{prefix}/work-slices")), 200) == slices
        assert expect(call(payload("POST", "/v1/mission-proposals", proposal_body)), 200) == proposal
        assert expect(call(payload("POST", approve_route, approval_body)), 200) == mission
        assert expect(call(payload("POST", approval_route, {"revision": 1})), 200) == approved
        assert expect(call(payload("POST", f"{prefix}/build", build_body)), 200) == graph
        assert expect(call(payload("POST", f"{prefix}/merge", merge_body)), 200) == {"request_id": merge_request}
        assert prompt_counts() == prompts_before_replay
        assert len((workspace / "review-prompt").read_text().splitlines()) == review_count
        assert git(home, "rev-parse", "HEAD", cwd=api) != api_base
        assert git(home, "rev-parse", "HEAD", cwd=desktop) != desktop_base
        landing_by_project = {item["project_id"]: item["commit"] for item in done["merged"]}
        for project_id, checkout in zip(ids, (api, desktop)):
            witness = f"refs/sakti/mission-merge/{merge_request}/{project_id}"
            assert git(home, "rev-parse", witness, cwd=checkout) == landing_by_project[project_id]
            assert git(home, "rev-parse", "HEAD", cwd=checkout) == landing_by_project[project_id]

        if agent_configuration:
            assert expect(call(payload("POST", f"{prefix}/turns", specify_turn)), 200) == durable_turn
            replay = expect(call(payload("POST", "/v1/plan/turns", plan_body)), 200)
            assert replay["request_id"] == plan_request and replay["status"] == "completed", replay
            plan_cursor = expect(call(payload("GET", "/v1/plan")), 200)["cursor"]
            with delivery_activity(probe, startup, plan_cursor) as receive:
                expect(call(payload("POST", "/v1/plan/turns", {
                    **plan_body, "request_id": str(uuid.uuid4()), "text": "Plan after changing default",
                })), 202)
                assert receive()["event"]["type"] == "turn_started"
                assert receive()["event"]["type"] == "text_delta"
                assert receive()["event"]["status"] == "completed"
            assert (workspace / "models.log").read_text().splitlines()[-1] == "plan:fixture-review"
            print("Agent configuration Iroh passed: profile replay, role snapshots, restart, and delivered Mission")

        if toolkits:
            assert (workspace / "toolkit-worker-ok").exists()
            assert (workspace / "toolkit-checkpoint-ok").exists()
            assert not (api / "POST-CHECKPOINT.md").exists()
            assert (workspace / "toolkit-store-ok").exists()
            assert (workspace / "toolkit-verify-codedb-ok").exists() == bool(os.environ.get("SAKTI_CODEDB_BIN"))
            assert (workspace / "toolkit-verify-scan-ok").exists()
            bash_id = (workspace / "toolkit-bash-id").read_text()
            bash_spool = database.parent / "codemode-artifacts" / f"{bash_id}.bashlog"
            assert bash_spool.stat().st_mode & 0o777 == 0o400, bash_spool
            artifact_id = (workspace / "toolkit-overflow-id").read_text()
            artifact = expect(call(payload("GET", f"/v1/codemode/artifacts/{artifact_id}?offset=48000")), 200)
            assert artifact["content"] == 'x"' and artifact["total_bytes"] == 48002, artifact
            web_id = (workspace / "toolkit-web-overflow-id").read_text()
            web_artifact = expect(call(payload("GET", f"/v1/codemode/artifacts/{web_id}")), 200)
            assert web_artifact["content"] == "\u03b1" * 300 and web_artifact["total_bytes"] == 600, web_artifact
            assert (api / "TOOLKIT.md").read_text() == "anchored\n"
            assert (desktop / "CANONICAL.md").read_text() == "current\n"
            assert (desktop / "RECOVERY.md").read_text() == (
                "inserted\nheading\ncontext before\nrecovered target\ncontext after\nfooter\n"
            )
            assert (desktop / "PATCH-MOVED.md").read_text() == "b\na\na\n"
            assert (desktop / "PATCH-FIRST.md").read_text() == "kept\n"
            assert not (desktop / "PATCH-SOURCE.md").exists()
            assert not (desktop / "PATCH-DELETE.md").exists()
            assert not (api / "FOREIGN.md").exists()
            assert not (desktop / "FOREIGN.md").exists()
            assert (api / "SCRIPT-PROOF.md").read_text() == "scoped"
            skills = expect(call(payload("GET", skill_route)), 200)["skills"]
            assert next(skill for skill in skills if skill["skill_id"] == skill_id)["revision"] == 2
            with sqlite3.connect(f"{database.as_uri()}?mode=ro", uri=True) as db:
                owner = db.execute(
                    "SELECT scope, conversation_id, turn_id FROM codemode_overflow_artifacts WHERE artifact_id=?",
                    (artifact_id,),
                ).fetchone()
                receipts = db.execute(
                    "SELECT mission_id, attempt_id, generation, skill_id, revision FROM blood_skill_delivery_receipts"
                ).fetchall()
                script_runs = db.execute(
                    "SELECT ordinal, status FROM codemode_runs "
                    "WHERE scope='worker' AND conversation_id=? AND turn_id=? ORDER BY ordinal",
                    (slices[0]["slice"]["attempt_id"], slices[0]["slice"]["attempt_id"]),
                ).fetchall()
                script_states = db.execute("SELECT state FROM blood_script_runs WHERE name='dev'").fetchall()
                assert script_states == [("stopped",)], script_states
                state = db.execute(
                    "SELECT value_json FROM codemode_store WHERE scope='worker' AND conversation_id=? AND key=?",
                    (slices[0]["slice"]["attempt_id"], "wave-state"),
                ).fetchone()
                interrupted = db.execute(
                    "SELECT status, ended_ms FROM codemode_runs WHERE script_id=?", (interrupted_script,),
                ).fetchone()
                checkpoints = db.execute(
                    "SELECT checkpoint_ref FROM blood_worker_reports WHERE build_id=? AND attempt_id=?",
                    (graph["build_id"], slices[2]["slice"]["attempt_id"]),
                ).fetchall()
            witness_ref = f"refs/heads/sakti/w/{mission['mission_id']}/{slices[2]['slice']['attempt_id']}"
            witness = git(home, "rev-parse", "--verify", witness_ref, cwd=api)
            assert checkpoints == [(witness,)], checkpoints
            assert owner == ("worker", slices[0]["slice"]["attempt_id"], slices[0]["slice"]["attempt_id"]), owner
            assert receipts == [(mission["mission_id"], slices[0]["slice"]["attempt_id"], 0, skill_id, 1)], receipts
            assert script_runs and [ordinal for ordinal, _ in script_runs] == list(range(1, len(script_runs) + 1)), script_runs
            assert {"completed", "failed"} <= {status for _, status in script_runs}, script_runs
            assert all(status != "running" for _, status in script_runs), script_runs
            assert state and json.loads(state[0]) == {"version": 1, "labels": ["draft"]}, state
            assert interrupted and interrupted[0] == "interrupted" and interrupted[1] >= 1, interrupted
            provider.with_suffix(".js").write_text(f"""
const project = {json.dumps(ids[0])};
const page = await workspace_read_text({{project, path: "RESULT.md"}});
if (page.text !== "api-slice\\n") throw Error("delivered file missing");
const workers = await tool_call({{name:"worker.list",arguments:{{}}}});
if (!Array.isArray(workers.workers) || workers.workers.length === 0) throw Error("missing workers");
for (const name of ["workspace.write_text", "work_slice.manage", "subagent.run"]) {{
    let refused = false;
    try {{ await tool_call({{name,arguments:{{project,path:"DONE-EDIT.md",text:"denied"}}}}); }}
    catch (_) {{ refused = true; }}
    if (!refused) throw Error("unexpected completed Leader grant: " + name);
}}
const discovery = await tool_search({{query:"web_fetch"}});
const declaration = discovery.tools.find(t => t.name === "web_fetch");
if (!declaration) throw Error("missing completed Leader web_fetch declaration");
const codedb = await tool_search({{query:"codedb.symbol"}});
const hasCodeDb = codedb.tools.some(t => t.name === "codedb.symbol");
if (hasCodeDb !== {json.dumps(bool(os.environ.get("SAKTI_CODEDB_BIN")))}) {{
    throw Error("completed Leader CodeDB grant does not match configuration");
}}
if (hasCodeDb) {{
    const hit = await tool_call({{name:"codedb.symbol",arguments:{{project,name:"toolkit_api_marker"}}}});
    if (!hit.text.includes("toolkit_api_marker")) throw Error("missing completed Project symbol");
    let refused = false;
    try {{ await tool_call({{name:"codedb.symbol",arguments:{{project:"foreign",name:"toolkit_api_marker"}}}}); }}
    catch (_) {{ refused = true; }}
    if (!refused) throw Error("completed Leader CodeDB admitted a foreign Project");
}}
const web = await tool_call({{name:"web_fetch", arguments:{{url:"https://example.test/report",
    format:"markdown", max_chars:256, timeout_ms:8000}}}});
return {{verified:true, web, declaration}};
""")
            completed_turn = expect(call(payload("POST", f"{prefix}/turns", {
                "request_id": str(uuid.uuid4()), "text": "Inspect the completed Mission",
            })), 202)
            deadline = time.monotonic() + 40
            while True:
                turns = expect(call(payload("GET", f"{prefix}/conversation")), 200)["turns"]
                row = next(turn for turn in turns if turn["turn_id"] == completed_turn["turn_id"])
                if row["status"] == "completed":
                    break
                assert row["status"] in {"queued", "running"} and time.monotonic() < deadline, row
                time.sleep(0.05)
            assert git(home, "rev-parse", "HEAD", cwd=api) == landing_by_project[ids[0]]
            completed_web = json.loads((workspace / "toolkit-leader-web-result.json").read_text())
            web = completed_web["web"]
            assert web["url"] == "https://example.test/report", web
            assert web["final_url"] == "https://example.test/summary", web
            assert web["status"] == 200 and web["content_type"] == "text/html", web
            assert web["format"] == "markdown" and web["title"] == "Fixture page", web
            assert web["content"] == "\u03b1" * 256 and web["truncated"] is True, web
            assert web["overflow_id"], web
            leader_web_artifact = expect(
                call(payload("GET", f"/v1/codemode/artifacts/{web['overflow_id']}")), 200,
            )
            assert leader_web_artifact["content"] == "\u03b1" * 300, leader_web_artifact
            assert leader_web_artifact["total_bytes"] == 600, leader_web_artifact
            declaration = completed_web["declaration"]
            assert declaration["name"] == "web_fetch" and declaration["binding"] == "web_fetch", declaration
            assert declaration["namespace"] is None and declaration["isMcp"] is False, declaration
            assert declaration["inputSchema"] == {
                "type": "object",
                "properties": {
                    "url": {"type": "string"},
                    "format": {"type": "string", "enum": ["markdown", "text", "raw"]},
                    "max_chars": {"type": "integer"},
                    "timeout_ms": {"type": "integer"},
                },
                "required": ["url"],
                "additionalProperties": False,
            }, declaration["inputSchema"]
            assert declaration["outputSchema"] == {
                "type": "object",
                "properties": {
                    "url": {"type": "string"},
                    "final_url": {"type": "string"},
                    "status": {"type": "integer"},
                    "content_type": {"type": "string"},
                    "format": {"type": "string"},
                    "content": {"type": "string"},
                    "truncated": {"type": "boolean"},
                    "title": {"type": "string"},
                    "overflow_id": {"type": "string"},
                },
                "required": [
                    "url", "final_url", "status", "content_type",
                    "format", "content", "truncated",
                ],
                "additionalProperties": False,
            }, declaration["outputSchema"]
            assert declaration["summary"] == (
                "Fetch a public HTTP(S) URL and extract readable Markdown, plain text, or raw text."
            ), declaration["summary"]
            print("Toolkits Iroh passed: scoped script control, cleanup, and pinned skill receipt after restart")
        if workspace_check is not None:
            workspace_check(call, prefix, ids, (api, desktop))
        if inspection is not None:
            inspection(call, mission, proposal, graph, slices)

    print("Plan-to-delivery Iroh passed: Plan, Mission approval, Specify DAG, Build, Verify, Merge, replay and restart")


def check_mission_recovery(probe, library, database, home, *, restricted=False, lifecycle=False,
                           single_project=False, leader_takeover=False):
    """Recovery, permission guard, repair and fresh review over public Iroh."""
    plan_request = "a1111111-1111-4111-8111-111111111111"
    proposal_request = "a2222222-2222-4222-8222-222222222222"
    approval_request = "a3333333-3333-4333-8333-333333333333"
    specify_request = "a4444444-4444-4444-8444-444444444444"
    build_request = "a5555555-5555-4555-8555-555555555555"
    restrict_request = "a6666666-6666-4666-8666-666666666666"
    retry_api_request = "a7777777-7777-4777-8777-777777777777"
    retry_desktop_request = "a8888888-8888-4888-8888-888888888888"
    accept_request = "c2222222-2222-4222-8222-222222222222"
    accept_retry_api_request = "c3333333-3333-4333-8333-333333333333"
    accept_retry_desktop_request = "c4444444-4444-4444-8444-444444444444"
    pause_request = "a9999999-9999-4999-8999-999999999999"
    cancel_request = "b1111111-1111-4111-8111-111111111111"
    resume_request = "b2222222-2222-4222-8222-222222222222"
    retry_cancel_request = "b3333333-3333-4333-8333-333333333333"
    full_request = "b4444444-4444-4444-8444-444444444444"
    repair_request = "b5555555-5555-4555-8555-555555555555"
    stale_repair_request = "b6666666-6666-4666-8666-666666666666"
    repair_conflict_request = "b7777777-7777-4777-8777-777777777777"
    stale_merge_request = "b8888888-8888-4888-8888-888888888888"
    merge_request = "b9999999-9999-4999-8999-999999999999"
    missing_review = "c1111111-1111-4111-8111-111111111111"
    workspace = database.parent
    api = make_checkout(home, workspace / "api", "api baseline")
    desktop = None if single_project else make_checkout(home, workspace / "desktop", "desktop baseline")
    checkouts = (api,) if desktop is None else (api, desktop)
    for checkout in checkouts:
        (checkout / "check.sh").write_text("true\n" if restricted else "test -f RESULT.md\n")
        git(home, "add", "check.sh", cwd=checkout)
        if single_project:
            (checkout / "MOVE-ME.md").write_text("before move\n")
            (checkout / "DELETE-ME.md").write_text("delete fixture\n")
            git(home, "add", "MOVE-ME.md", "DELETE-ME.md", cwd=checkout)
        git(home, "commit", "-qm", "add pinned check", cwd=checkout)
    checkout_bases = [git(home, "rev-parse", "HEAD", cwd=checkout) for checkout in checkouts]
    api_base = checkout_bases[0]
    desktop_base = checkout_bases[-1]

    # Fake ACP fixture with bounded gates for pause and cancel, plus a review
    # fixture that requests changes first and passes after the appended repair.
    provider = workspace / "mission-recovery-acp"
    provider.write_text(
        f"#!{sys.executable}\n"
        + r'''
import json
import sys
import time
import traceback
from pathlib import Path

root = Path(__file__).parent

def log_provider_failure(kind, value, stack):
    with (root / "provider-errors.log").open("a") as handle:
        traceback.print_exception(kind, value, stack, file=handle)

sys.excepthook = log_provider_failure

def send(frame):
    print(json.dumps({"jsonrpc": "2.0", **frame}), flush=True)

def log(stage):
    with (root / "prompts.log").open("a") as handle:
        handle.write(stage + "\n")

def bump(name):
    path = root / (name + ".count")
    count = int(path.read_text()) + 1 if path.exists() else 1
    path.write_text(str(count))
    return count

def wait_gate(name, seconds=20):
    deadline = time.monotonic() + seconds
    while not (root / name).exists():
        assert time.monotonic() < deadline, "gate not released: " + name
        time.sleep(0.02)

def tool(transport, code):
    send({"method": transport["call"], "id": 42, "params": {
        "sessionId": "mission-recovery-fixture", "binding": transport["binding"],
        "name": "sakti_codemode", "arguments": {"code": code},
    }})
    reply = json.loads(sys.stdin.readline())
    assert reply["id"] == 42 and not reply["result"]["isError"], reply
    return json.loads(reply["result"]["content"][0]["text"])

def write_tool(transport, project, path, text):
    args = json.dumps({"project": project, "path": path, "text": text})
    tool(transport, "await workspace_write_text(" + args + "); return {ok:true};")

for line in sys.stdin:
    msg = json.loads(line)
    if msg["method"] == "session/prompt":
        params = msg["params"]
        prompt = json.dumps(params)
        transport = (params.get("_meta") or {}).get("saktiTools")
        verifying = "Verify reviewer" in prompt
        if "Plan both Projects" in prompt:
            transport = None
        if "Inspect the pinned Leader Project" in prompt or "Inspect the pinned Specify Project" in prompt:
            if "Inspect the pinned Leader Project" in prompt:
                wait_gate("leader-child-go")
            projects = json.loads((root / "projects.json").read_text())
            code = (
                "const page = await read({path:'README.md',project:" + json.dumps(projects[0]) + "});"
                "if (!page.content.includes('api baseline')) throw Error('wrong Leader Project pin');"
                "let denied = false;"
                "try { await read({path:'README.md',project:" + json.dumps(projects[1]) + "}); }"
                "catch (_) { denied = true; }"
                "if (!denied) throw Error('read a Project outside the child grant');"
                "return true;"
            )
            assert tool(transport, code) is True
            send({"method": "session/update", "params": {
                "sessionId": "mission-recovery-fixture", "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": {"type": "text", "text": "Leader child read the pinned Project"},
                },
            }})
        elif transport and not verifying:
            deliverable = next(
                (name for name in (
                    "api-slice", "desktop-slice", "acceptance-slice", "repair-slice", "replacement-slice",
                ) if f"({name})" in prompt),
                None,
            )
            if deliverable is not None:
                log("worker:" + deliverable)
                count = bump(deliverable)
                projects = json.loads((root / "projects.json").read_text())
                api_project = projects[0]
                desktop_project = projects[1]
                if deliverable == "api-slice":
                    if count == 1:
                        write_tool(transport, api_project, "PARTIAL.md", "partial\n")
                        (root / "api-partial-ready").touch()
                        wait_gate("release-api")
                    else:
                        code = (
                            'const prior = await workspace_read_text('
                            + json.dumps({"project": api_project, "path": "PARTIAL.md"})
                            + '); if (!prior.text.includes("partial")) throw Error("lost partial edit");'
                            + 'await workspace_write_text('
                            + json.dumps({"project": api_project, "path": "RESULT.md", "text": "api-slice\n"})
                            + '); return {ok:true};'
                        )
                        tool(transport, code)
                elif deliverable == "desktop-slice":
                    if count == 1:
                        (root / "desktop-gated").touch()
                        wait_gate("release-desktop")
                    else:
                        write_tool(transport, desktop_project, "RESULT.md", "desktop-slice\n")
                elif deliverable == "acceptance-slice":
                    code = (
                        'const prior = await workspace_read_text('
                        + json.dumps({"project": api_project, "path": "RESULT.md"})
                        + '); if (!prior.text.includes("api-slice")) throw Error("wrong base");'
                        + 'await workspace_write_text('
                        + json.dumps({"project": api_project, "path": "ACCEPTANCE.md", "text": "checked\n"})
                        + '); return {ok:true};'
                    )
                    tool(transport, code)
                elif deliverable == "replacement-slice":
                    write_tool(transport, api_project, "REPLACEMENT.md", "replacement-slice\n")
                else:
                    write_tool(transport, api_project, "REPAIR.md", "repair-slice\n")
            elif "Take over the frozen API slice" in prompt:
                result = tool(transport, (root / "leader-takeover.js").read_text())
                receipt = root / "leader-takeover.tmp"
                receipt.write_text(json.dumps(result))
                receipt.replace(root / "leader-takeover.json")
            elif "Cancel this draft" in prompt:
                log("specify-gated")
                wait_gate("release-specify")
            else:
                log("specify")
                scope = {"sessionId": "mission-recovery-fixture", "binding": transport["binding"]}
                send({"method": transport["list"], "id": "discover", "params": scope})
                discovery = json.loads(sys.stdin.readline())
                assert discovery["id"] == "discover", discovery
                assert discovery["result"]["tools"][0]["name"] == "sakti_codemode", discovery
                send({"method": transport["call"], "id": 43, "params": {
                    **scope, "name": "sakti_codemode", "arguments": {
                        "code": Path(__file__).with_suffix(".js").read_text(),
                    },
                }})
                reply = json.loads(sys.stdin.readline())
                assert reply["id"] == 43 and not reply["result"]["isError"], reply
                assert json.loads(reply["result"]["content"][0]["text"]) == {"verified": True}, reply
                send({"method": "session/update", "params": {
                    "sessionId": "mission-recovery-fixture", "update": {
                        "sessionUpdate": "agent_message_chunk",
                        "content": {"type": "text", "text": "Spec proposed"},
                    },
                }})
        elif "read-only advisory turn" in prompt:
            assert transport is None and "unsupported_permission_mode" in prompt, prompt
            log("specify-recovery")
            send({"method": "session/update", "params": {
                "sessionId": "mission-recovery-fixture", "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": {"type": "text", "text": "Two blocked Work Slices need attention."},
                },
            }})
        elif verifying:
            log("verify")
            count = bump("verify")
            with (root / "review-prompt").open("a") as handle:
                handle.write(prompt + "\n")
            project = json.loads((root / "projects.json").read_text())[0]
            verdict = {"verdict": "findings", "findings": [{
                "project_id": project, "summary": "Add the repair marker.", "evidence": "The repair marker is missing.",
            }]} if count == 1 else {"verdict": "passed", "summary": "Both Projects pass after repair."}
            if transport:
                code = (
                    "await tool_call({name:'verify.commit',arguments:{project:" + json.dumps(project) + "}});"
                    "return await tool_call({name:'verify.submit_verdict',arguments:" + json.dumps(verdict) + "});"
                )
                send({"method": transport["call"], "id": 80, "params": {
                    "sessionId": "mission-recovery-fixture", "binding": transport["binding"],
                    "name": "sakti_codemode", "arguments": {"code": code},
                }})
                reply = json.loads(sys.stdin.readline())
                assert reply["id"] == 80 and not reply["result"]["isError"], reply
            elif count == 1:
                verdict["verdict"] = "changes_requested"
                verdict["findings"] = [{"summary": "Add the repair marker."}]
            send({"method": "session/update", "params": {
                "sessionId": "mission-recovery-fixture", "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": {"type": "text", "text": json.dumps(verdict)},
                },
            }})
        else:
            log("plan")
            send({"method": "session/update", "params": {
                "sessionId": "mission-recovery-fixture", "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": {"type": "text", "text": "Plan covers both Projects."},
                },
            }})
    result = {
        "initialize": {"protocolVersion": 1},
        "_auth/status": {"authenticated": True, "configError": None},
        "session/new": {"sessionId": "mission-recovery-fixture"},
        "session/prompt": {"stopReason": "end_turn"},
    }[msg["method"]]
    send({"id": msg["id"], "result": result})
'''
    )
    provider.chmod(0o700)
    env = {
        "SAKTI_BLOOD_PLAN_DB": str(database),
        "SAKTI_BLOOD_SPECIFY": "1",
        "SAKTI_BLOOD_BUILD": "1",
        "SAKTI_BLOOD_MULTI_PROJECT": "1",
        "SAKTI_BLOOD_VERIFY": "1",
        "SAKTI_BLOOD_DATA_DIR": str(workspace),
        "SAKTI_BLOOD_VIBE_BIN": str(provider),
        "SAKTI_BLOOD_VIBE_CWD": str(workspace),
        "SAKTI_BLOOD_CODEMODE_HELPER": str(library.with_name("sakti-psychoscript-helper")),
    }

    if restricted or leader_takeover:
        env["SAKTI_BLOOD_WEB_FETCH_HELPER"] = write_fixture_web_helper(workspace)
    if restricted:
        python = Path(sys.executable).resolve()
        root = Path(*python.parts[:4])
        closure = subprocess.check_output(["nix-store", "-qR", root], text=True).splitlines()
        fixture = Path(__file__).with_name("restricted_worker_acp.py").read_text()
        env["SAKTI_BLOOD_RESTRICTED_PROVIDER"] = json.dumps({
            "launcher": shutil.which("bwrap"),
            "executable": str(python),
            "runtime_roots": closure,
            "arguments": ["-I", "-c", fixture, str(api), "web-fetch",
                          "scan-names:" + json.dumps([path.name for path in checkouts])]
                         + (["structured"] if single_project else []),
        })
        (workspace / "verify.count").write_text("1")

    def payload(method, path, body=None):
        return json.dumps(envelope(method, path, body)).encode()

    def expect(reply, status):
        assert reply["status"] == status, reply
        return reply["body"]

    def prompt_counts():
        log = workspace / "prompts.log"
        return Counter(log.read_text().splitlines()) if log.exists() else Counter()

    def wait_file(path, timeout=20):
        deadline = time.monotonic() + timeout
        while not path.exists():
            assert time.monotonic() < deadline, f"fixture marker missing: {path.name}"
            time.sleep(0.02)

    def wait_log(text, count=1, timeout=30):
        deadline = time.monotonic() + timeout
        while prompt_counts()[text] < count:
            assert time.monotonic() < deadline, (text, prompt_counts(), workspace / "prompts.log")
            time.sleep(0.05)

    document = "# Mission recovery\n\nImplement the reviewed change and repair.\n"
    with ExitStack() as host_stack:
        call, startup = host_stack.enter_context(
            iroh_host(probe, library, database, plan_env=env, crash=restricted or lifecycle)
        )

        def restart_restricted():
            host_stack.close()
            return host_stack.enter_context(iroh_host(probe, library, database, plan_env=env))[0]
        projects = [
            expect(call(payload("POST", "/v1/projects", {"path": str(path)})), 201)
            for path in checkouts
        ]
        ids = [project["project_id"] for project in projects]
        canonical_ids = sorted(ids)
        bases = dict(zip(ids, checkout_bases))
        assert len(set(ids)) == len(checkouts), ids
        (workspace / "projects.json").write_text(json.dumps(ids))
        if restricted:
            assert [project["name"] for project in projects] == [path.name for path in checkouts], projects

        plan_body = {
            "request_id": plan_request,
            "text": "Plan both Projects",
            "project_ids": ids,
        }
        with delivery_activity(probe, startup) as receive:
            accepted = call(payload("POST", "/v1/plan/turns", plan_body))
            assert accepted["status"] == 202, accepted
            assert receive()["event"]["type"] == "turn_started"
            delta = receive()
            assert delta["event"] == {"type": "text_delta", "delta": "Plan covers both Projects."}
            terminal = receive()
            assert terminal["event"]["status"] == "completed", terminal
        saved_plan = expect(call(payload("GET", "/v1/plan")), 200)
        plan_turn = next(turn for turn in saved_plan["turns"] if turn["request_id"] == plan_request)
        assert plan_turn["status"] == "completed", plan_turn

        proposal_body = {
            "request_id": proposal_request,
            "plan_request_id": plan_request,
            "title": "Mission recovery",
            "markdown": document,
            "project_ids": ids,
        }
        proposal = expect(call(payload("POST", "/v1/mission-proposals", proposal_body)), 202)
        assert proposal["revision"] == 1, proposal
        approval_body = {"request_id": approval_request, "revision": 1}
        approve_route = f"/v1/mission-proposals/{proposal['proposal_id']}/approve"
        mission = expect(call(payload("POST", approve_route, approval_body)), 202)
        assert mission["project_ids"] == canonical_ids, mission
        assert uuid_text(mission["mission_id"]), mission
        prefix = f"/v1/missions/{mission['mission_id']}"

        def lifecycle_state():
            return expect(call(payload("GET", f"{prefix}/lifecycle")), 200)

        if lifecycle:
            assert lifecycle_state()["phase"] == "specify"
            cancelled = expect(call(payload("POST", f"{prefix}/turns", {
                "request_id": str(uuid.uuid4()), "text": "Cancel this draft",
            })), 202)
            wait_log("specify-gated")
            cancel = {"request_id": str(uuid.uuid4()), "turn_id": cancelled["turn_id"]}
            cancel_route = f"{prefix}/turns/cancel"
            expect(call(payload("POST", cancel_route, cancel)), 202)
            expect(call(payload("POST", cancel_route, cancel)), 200)
            turns = expect(call(payload("GET", f"{prefix}/conversation")), 200)["turns"]
            assert turns[-1]["status"] == "interrupted" and turns[-1]["error_code"] == "user_cancelled", turns
            (workspace / "release-specify").touch()

        # Specify turn proposes the baseline DAG and pinned check.
        dependencies = ["api-slice"] if single_project else ["api-slice", "desktop-slice"]
        deliverables = [
            {"id": "api-slice", "title": "API", "project_id": ids[0], "requires": [], "reference_ids": []},
            {"id": "acceptance-slice", "title": "Acceptance", "project_id": ids[0],
             "requires": dependencies, "reference_ids": []},
        ]
        if not single_project:
            deliverables.insert(1, {
                "id": "desktop-slice", "title": "Desktop", "project_id": ids[1],
                "requires": [], "reference_ids": [],
            })
        provider.with_suffix(".js").write_text(
            f"""
const api = {json.dumps(ids[0])};
const a = await workspace_read_text({{project: api, path: "README.md"}});
if (!a.text.includes("api baseline")) throw Error("wrong api base");
for (const project of {json.dumps(ids[1:])}) {{
    const d = await workspace_read_text({{project, path: "README.md"}});
    if (!d.text.includes("desktop baseline")) throw Error("wrong desktop base");
}}
const markdown = {json.dumps(document)};
await workspace_write_text({{project: api, path: "SPEC.md", text: markdown}});
const proposal = await specify_propose({{
    markdown,
    projects: {json.dumps(ids)},
    deliverables: {json.dumps(deliverables)},
    verification_check: {{script: "check.sh", source: "pinned_base"}},
}});
if (proposal.revision !== 1) throw Error("unexpected revision");
return {{verified: true}};
"""
        )
        if leader_takeover:
            specify_script = provider.with_suffix(".js")
            specify_script.write_text(f"""
const child = await tool_call({{
  name: "subagent.run",
  arguments: {{preset: "explore", task: "Inspect the pinned Specify Project",
              projects: [{json.dumps(ids[0])}]}},
}});
if (child.summary !== "Leader child read the pinned Project") throw Error(JSON.stringify(child));
""" + specify_script.read_text())
        specify_turn = {"request_id": specify_request, "text": "Write the specification"}
        with delivery_activity(
            probe, startup,
            expect(call(payload("GET", f"{prefix}/conversation")), 200)["cursor"] if lifecycle else 0,
            scope="specify", conversation=mission["mission_id"],
        ) as receive:
            accepted = call(payload("POST", f"{prefix}/turns", specify_turn))
            assert accepted["status"] == 202, accepted
            assert receive()["event"]["type"] == "turn_started"
            delta = receive()
            assert delta["event"] == {"type": "text_delta", "delta": "Spec proposed"}, delta
            terminal = receive()
            assert terminal["event"]["status"] == "completed", terminal
        revision = 1
        if lifecycle:
            current = expect(call(payload("GET", f"{prefix}/specification")), 200)["current"]
            proposal = current["proposal"]
            proposal["deliverables"].append({
                "id": "retired-slice", "title": "Old follow-up", "project_id": ids[0],
                "requires": ["acceptance-slice"], "reference_ids": [],
            })
            content = {
                "markdown": proposal["markdown"],
                "projects": [{"project_id": project, "markdown": proposal["markdown"]} for project in ids],
                "deliverables": proposal["deliverables"],
            }
            save = {"request_id": str(uuid.uuid4()), "expected_revision": revision, "content": content}
            saved = expect(call(payload("PUT", f"{prefix}/specification", save)), 201)
            assert saved == expect(call(payload("PUT", f"{prefix}/specification", save)), 200)
            revision = saved["revision"]
            expect(call(payload("POST", f"{prefix}/specification/approval", {"revision": 1})), 409)
        approved = expect(call(payload("POST", f"{prefix}/specification/approval", {"revision": revision})), 200)
        assert approved["confirmed"] and approved["revision"] == revision, approved

        def slices_of():
            items = expect(call(payload("GET", f"{prefix}/work-slices")), 200)
            return {item["slice"]["slice_id"]: item for item in items}

        def wait_slices(predicate, timeout=45):
            deadline = time.monotonic() + timeout
            while True:
                items = slices_of()
                if predicate(items):
                    return items
                assert time.monotonic() < deadline, items
                time.sleep(0.05)

        def worker(attempt, operation, request_id, status):
            route = f"{prefix}/workers/{attempt}/{operation}"
            body = {"request_id": request_id}
            ack = expect(call(payload("POST", route, body)), status)
            assert ack == {"request_id": request_id}, ack
            return ack

        def permission(mode, request_id, status):
            route = f"{prefix}/workers/permission-mode"
            body = {"request_id": request_id, "permission_mode": mode}
            ack = expect(call(payload("PUT", route, body)), status)
            assert ack == {"request_id": request_id}, ack
            return ack

        # Restricted mode blocks dispatch before ACP and stays stable.
        permission("ask_for_approval", restrict_request, 202)
        permission("ask_for_approval", restrict_request, 200)
        conflict = expect(call(payload("PUT", f"{prefix}/workers/permission-mode", {
            "request_id": restrict_request, "permission_mode": "full_access",
        })), 409)
        assert conflict == {"code": "idempotency_conflict"}, conflict

        build_body = {"request_id": build_request, "revision": revision}
        graph = expect(call(payload("POST", f"{prefix}/build", build_body)), 202)
        assert [project["base_commit"] for project in graph["projects"]] == [
            bases[pid] for pid in canonical_ids
        ], graph
        assert expect(call(payload("POST", f"{prefix}/build", build_body)), 200) == graph

        if restricted:
            check_restricted_delivery(call, restart_restricted, payload, expect, prefix, api, desktop, workspace)
            return

        def restricted_done(items):
            return all(
                items[name]["slice"]["state"] == "failed"
                for name in ("api-slice", "desktop-slice")
            )

        slices = wait_slices(restricted_done)
        failed_attempts = {}
        for name in ("api-slice", "desktop-slice"):
            slice_view = slices[name]["slice"]
            assert slice_view["error_code"] == "unsupported_permission_mode", slices[name]
            assert uuid_text(slice_view["attempt_id"]), slice_view
            failed_attempts[name] = slice_view["attempt_id"]
        assert slices["acceptance-slice"]["slice"]["state"] == "queued", slices
        assert prompt_counts()["worker:api-slice"] == 0
        assert prompt_counts()["worker:desktop-slice"] == 0
        for attempt_id in failed_attempts.values():
            assert expect(call(payload("GET", f"{prefix}/workers/{attempt_id}/permissions")), 200) == []
            missing = f"{prefix}/workers/{attempt_id}/permissions/f1111111-1111-4111-8111-111111111111"
            answer = {
                "request_id": "f2222222-2222-4222-8222-222222222222",
                "decision": "allow",
            }
            assert expect(call(payload("POST", missing, answer)), 409) == {"code": "stale_state"}
        blocked_snapshot = [
            (name, slices[name]["slice"]["state"], slices[name]["slice"]["error_code"],
             slices[name]["slice"]["attempt_id"])
            for name in sorted(slices)
        ]
        time.sleep(0.25)
        stable = slices_of()
        assert [
            (name, stable[name]["slice"]["state"], stable[name]["slice"]["error_code"],
             stable[name]["slice"]["attempt_id"])
            for name in sorted(stable)
        ] == blocked_snapshot
        assert prompt_counts()["worker:api-slice"] == 0

        lifecycle_prompts = Counter()
        if lifecycle:
            snapshot = lifecycle_state()
            assert snapshot["phase"] == "build" and snapshot["spec_revision"] == revision, snapshot
            recovery_body = {
                "request_id": str(uuid.uuid4()), "recovery_build_id": graph["build_id"],
                "text": "Explain the blocker.",
            }
            recovery_route = f"{prefix}/turns"
            recovery_turn = expect(call(payload("POST", recovery_route, recovery_body)), 202)
            deadline = time.monotonic() + 20
            while True:
                turns = expect(call(payload("GET", f"{prefix}/conversation")), 200)["turns"]
                recovery_turn = next(turn for turn in turns if turn["turn_id"] == recovery_turn["turn_id"])
                if recovery_turn["status"] == "completed":
                    break
                assert time.monotonic() < deadline, recovery_turn
                time.sleep(0.05)
            assert recovery_turn["assistant_text"] == "Two blocked Work Slices need attention.", recovery_turn
            assert expect(call(payload("POST", recovery_route, recovery_body)), 200) == recovery_turn
            assert lifecycle_state() == snapshot
            adjust_route = f"{prefix}/work-slices/adjust"
            adjustment = {
                "request_id": str(uuid.uuid4()), "build_id": graph["build_id"], "retire": ["retired-slice"],
                "add": [{
                    "id": "replacement-slice", "title": "New follow-up", "project_id": ids[0],
                    "requires": ["acceptance-slice"], "reference_ids": [],
                }],
            }
            receipt = expect(call(payload("POST", adjust_route, adjustment)), 202)
            assert receipt == expect(call(payload("POST", adjust_route, adjustment)), 200)
            assert receipt["retired"] == ["retired-slice"] and receipt["added"] == ["replacement-slice"]
            assert "retired-slice" not in slices_of()
            assert expect(call(payload("POST", f"{prefix}/build", build_body)), 200) == graph
            active_slices = expect(call(payload("GET", f"{prefix}/build")), 200)["slices"]
            assert {item["id"] for item in active_slices} == {
                "api-slice", "desktop-slice", "acceptance-slice", "replacement-slice",
            }, active_slices
            lifecycle_prompts.update({"specify-gated": 1, "specify-recovery": 1, "worker:replacement-slice": 1})

        # The other restricted mode also fails closed before ACP.
        permission("accept_edits", accept_request, 202)
        permission("accept_edits", accept_request, 200)
        conflict = expect(call(payload("PUT", f"{prefix}/workers/permission-mode", {
            "request_id": accept_request, "permission_mode": "full_access",
        })), 409)
        assert conflict == {"code": "idempotency_conflict"}, conflict
        worker(failed_attempts["api-slice"], "retry", accept_retry_api_request, 202)
        worker(failed_attempts["api-slice"], "retry", accept_retry_api_request, 200)
        worker(failed_attempts["desktop-slice"], "retry", accept_retry_desktop_request, 202)
        worker(failed_attempts["desktop-slice"], "retry", accept_retry_desktop_request, 200)
        slices = wait_slices(restricted_done)
        for name in ("api-slice", "desktop-slice"):
            slice_view = slices[name]["slice"]
            assert slice_view["error_code"] == "unsupported_permission_mode", slices[name]
            assert uuid_text(slice_view["attempt_id"]), slice_view
            assert slice_view["attempt_id"] != failed_attempts[name], slices[name]
            failed_attempts[name] = slice_view["attempt_id"]
        assert slices["acceptance-slice"]["slice"]["state"] == "queued", slices
        assert prompt_counts()["worker:api-slice"] == 0
        assert prompt_counts()["worker:desktop-slice"] == 0
        for attempt_id in failed_attempts.values():
            assert expect(call(payload("GET", f"{prefix}/workers/{attempt_id}/permissions")), 200) == []
        time.sleep(0.25)
        stable = slices_of()
        assert [
            (name, stable[name]["slice"]["state"], stable[name]["slice"]["error_code"],
             stable[name]["slice"]["attempt_id"])
            for name in sorted(stable)
        ] == [
            (name, slices[name]["slice"]["state"], slices[name]["slice"]["error_code"],
             slices[name]["slice"]["attempt_id"])
            for name in sorted(slices)
        ]
        assert prompt_counts()["worker:api-slice"] == 0

        # Full access lets explicit retries start; pause and cancel then race
        # the running attempts behind bounded ACP gates.
        permission("full_access", full_request, 202)
        permission("full_access", full_request, 200)
        worker(failed_attempts["api-slice"], "retry", retry_api_request, 202)
        worker(failed_attempts["api-slice"], "retry", retry_api_request, 200)
        worker(failed_attempts["desktop-slice"], "retry", retry_desktop_request, 202)
        worker(failed_attempts["desktop-slice"], "retry", retry_desktop_request, 200)

        def both_running(items):
            return all(
                items[name]["slice"]["state"] == "running"
                for name in ("api-slice", "desktop-slice")
            )

        slices = wait_slices(both_running)
        api_attempt = slices["api-slice"]["slice"]["attempt_id"]
        desktop_attempt = slices["desktop-slice"]["slice"]["attempt_id"]
        assert uuid_text(api_attempt) and api_attempt != failed_attempts["api-slice"]
        assert uuid_text(desktop_attempt) and desktop_attempt != failed_attempts["desktop-slice"]
        wait_file(workspace / "api-partial-ready")
        wait_file(workspace / "desktop-gated")
        wait_log("worker:api-slice")
        wait_log("worker:desktop-slice")

        if not lifecycle:
            worker(api_attempt, "pause", pause_request, 202)
            worker(api_attempt, "pause", pause_request, 200)
            conflict = expect(call(payload("POST", f"{prefix}/workers/{desktop_attempt}/cancel", {
                "request_id": pause_request,
            })), 409)
            assert conflict == {"code": "idempotency_conflict"}, conflict
            worker(desktop_attempt, "cancel", cancel_request, 202)
            worker(desktop_attempt, "cancel", cancel_request, 200)

            (workspace / "release-api").write_text("go\n")
            (workspace / "release-desktop").write_text("go\n")

            def settled(items):
                return all(
                    items[name]["slice"]["state"] == "interrupted"
                    for name in ("api-slice", "desktop-slice")
                )

            slices = wait_slices(settled)
            api_settled = slices["api-slice"]["slice"]
            desktop_settled = slices["desktop-slice"]["slice"]
            assert api_settled["attempt_id"] == api_attempt, slices
            assert desktop_settled["attempt_id"] == desktop_attempt, slices
            assert api_settled["error_code"] and "pause" in api_settled["error_code"], slices
            assert desktop_settled["error_code"] and "cancel" in desktop_settled["error_code"], slices
            assert slices["acceptance-slice"]["slice"]["state"] == "queued", slices
            assert git(home, "rev-parse", "HEAD", cwd=api) == api_base
            assert git(home, "rev-parse", "HEAD", cwd=desktop) == desktop_base
            if leader_takeover:
                mode = {"permission_mode": "ask_for_approval"}
                assert expect(call(payload("PUT", f"{prefix}/permission-mode", mode)), 200) == mode
                (workspace / "leader-takeover.js").write_text("""
const manage = (args) => tool_call({name: "work_slice.manage", arguments: args});
const subagents = await tool_search({query: "subagent.run"});
const subagentDoc = subagents.tools.find(tool => tool.name === "subagent.run");
if (!subagentDoc?.summary.startsWith("Delegate a bounded task to explore or general.")
    || !subagentDoc.inputSchema.properties.preset.enum.includes("explore")) {
    throw Error("missing Build Leader subagent declaration");
}
for (const [name, property] of [["orchestration.status", null], ["worker.message", "text"],
                                ["work_slice.manage", "action"]]) {
    const found = await tool_search({query: name});
    const declaration = found.tools.find(tool => tool.name === name);
    if (!declaration?.summary || declaration.inputSchema.type !== "object"
        || (property && !declaration.inputSchema.properties[property])) {
        throw Error("missing live Leader declaration for " + name);
    }
}
const before = await tool_call({name: "orchestration.status", arguments: {}});
const workers = await tool_call({name: "worker.list", arguments: {}});
const child = await tool_call({
  name: "subagent.run",
  arguments: {preset: "explore", task: "Inspect the pinned Leader Project", background: true,
              projects: [PROJECT_ID]},
});
if (child.status !== "running") throw Error(JSON.stringify(child));
async function takeoverUnavailable(project) {
  try { await workspace_read_text({project, path: "PARTIAL.md"}); }
  catch (_) { return true; }
  return false;
}
if (!(await takeoverUnavailable("slice:api-slice"))) throw Error("mounted before takeover");
const started = await manage({slice_id: "api-slice", action: "take_over", reason: "Continue the paused work"});
if (!started.taken_over) throw Error(JSON.stringify(started));
const partial = await workspace_read_text({project: started.project, path: "PARTIAL.md"});
if (partial.text !== "partial\\n") throw Error("wrong takeover Worktree contents");
let denied = false;
try {
  await workspace_write_text({project: started.project, path: "DENIED.md", text: "denied\\n"});
} catch (error) {
  denied = String(error).includes("denied");
}
if (!denied) throw Error("Leader write did not respect denial");
await workspace_write_text({project: started.project, path: "LEADER.md", text: "completed by Leader\\n"});
const completion = {slice_id: "api-slice", action: "complete_takeover", summary: "Preserved the partial edit"};
const completed = await manage(completion);
if (!completed.completed) throw Error(JSON.stringify(completed));
if (!(await takeoverUnavailable(started.project))) throw Error("still mounted after completion");
const replay = await manage(completion);
const web = await web_fetch({url: "https://example.test/report", max_chars: 256, timeout_ms: 8000});
if (!web.truncated || !web.overflow_id) throw Error("missing Leader web overflow");
return {before, workers, child, started, completed, replay, web};
""".replace("PROJECT_ID", json.dumps(ids[0])))
                leader = expect(call(payload("POST", f"{prefix}/turns", {
                    "request_id": str(uuid.uuid4()), "text": "Take over the frozen API slice",
                })), 202)
                outcome = workspace / "leader-takeover.json"
                deadline = time.monotonic() + 40
                decisions = {"DENIED.md": "deny", "LEADER.md": "approve_once"}
                answered = {}
                leader_tree = workspace / "worker-worktrees" / api_attempt
                while not outcome.exists():
                    conversation = expect(call(payload("GET", f"{prefix}/conversation")), 200)
                    turn = next(t for t in conversation["turns"] if t["turn_id"] == leader["turn_id"])
                    provider_log = workspace / "provider-errors.log"
                    assert turn["status"] in {"queued", "running"}, (
                        turn, provider_log.read_text() if provider_log.exists() else "",
                    )
                    assert time.monotonic() < deadline, turn
                    pending = (turn.get("activity") or {}).get("pending_approval")
                    if pending:
                        approval_id, path = pending["approval_id"], pending["path"]
                        assert pending["current_mode"] == "ask_for_approval", pending
                        assert pending["scope"] == "specify" and pending["turn_id"] == leader["turn_id"], pending
                        assert path in decisions and path not in answered, pending
                        assert (leader_tree / "PARTIAL.md").read_text() == "partial\n"
                        assert not (leader_tree / path).exists(), path
                        expect(call(payload("POST", f"/v1/codemode/approvals/{approval_id}", {
                            "decision": decisions[path],
                        })), 200)
                        answered[path] = approval_id
                    time.sleep(0.08)
                assert answered.keys() == decisions.keys(), answered
                activity_path = f"/v1/chat-stream/specify/{mission['mission_id']}"
                activity = expect(call(payload("GET", activity_path)), 200)
                approval_events = [
                    frame for frame in activity["events"]
                    if frame["turn_id"] == leader["turn_id"]
                    and frame["event"]["type"] in {"approval_pending", "approval_resolved"}
                ]
                approval_events.sort(key=lambda frame: frame["seq"])
                actual = [
                    (event["type"], event["approval"]["approval_id"], event["approval"]["status"])
                    if event["type"] == "approval_pending"
                    else (event["type"], event["approval_id"], event["status"])
                    for event in (frame["event"] for frame in approval_events)
                ]
                assert actual == [
                    ("approval_pending", answered["DENIED.md"], "pending"),
                    ("approval_resolved", answered["DENIED.md"], "denied"),
                    ("approval_pending", answered["LEADER.md"], "pending"),
                    ("approval_resolved", answered["LEADER.md"], "approved"),
                ], approval_events
                assert not (leader_tree / "DENIED.md").exists()
                result = json.loads(outcome.read_text())
                artifact = expect(call(payload("GET", f"/v1/codemode/artifacts/{result['web']['overflow_id']}")), 200)
                assert artifact["content"] == "\u03b1" * 300, artifact
                assert result["started"]["attempt_id"] == api_attempt, result
                assert result["started"]["fenced_version"] == result["started"]["prior_version"] + 1, result
                assert result["completed"] == result["replay"], result
                assert result["completed"]["attempt_id"] == api_attempt, result
                assert api_attempt in json.dumps(result["before"]), result
                assert api_attempt in json.dumps(result["workers"]), result
                witness = (f"refs/sakti/leader-checkpoints/{mission['mission_id']}/{api_attempt}/"
                           f"{result['started']['fenced_version']}")
                assert git(home, "rev-parse", "--verify", witness, cwd=api) == result["completed"]["result_commit"]
                assert git(home, "show", f"{witness}:PARTIAL.md", cwd=api) == "partial"
                assert git(home, "show", f"{witness}:LEADER.md", cwd=api) == "completed by Leader"
                slices = wait_slices(lambda items: items["api-slice"]["slice"]["state"] == "integrated")
                assert slices["api-slice"]["slice"]["attempt_id"] == api_attempt, slices
                assert prompt_counts()["worker:api-slice"] == 1, prompt_counts()
                deadline = time.monotonic() + 35
                while True:
                    conversation = expect(call(payload("GET", f"{prefix}/conversation")), 200)
                    turn = next(t for t in conversation["turns"] if t["turn_id"] == leader["turn_id"])
                    if turn["status"] == "completed":
                        assert not (turn.get("activity") or {}).get("pending_approval"), turn
                        break
                    assert turn["status"] == "running" and time.monotonic() < deadline, turn
                    time.sleep(0.08)
                (workspace / "leader-child-go").touch()
                child_id = result["child"]["child_run_id"]
                deadline = time.monotonic() + 35
                with sqlite3.connect(f"{database.as_uri()}?mode=ro", uri=True) as db:
                    while True:
                        child = db.execute(
                            "SELECT s.status,json_extract(s.result_json,'$.summary') FROM subagent_runs s "
                            "JOIN subagent_assignments a ON a.child_id=s.id "
                            "JOIN subagent_attempts x ON x.attempt_id=a.current_attempt "
                            "WHERE s.id=? AND s.parent_scope='specify' AND s.parent_id=?",
                            (child_id, leader["turn_id"]),
                        ).fetchone()
                        if child == ("completed", "Leader child read the pinned Project"):
                            break
                        provider_log = workspace / "provider-errors.log"
                        assert child and child[0] == "running" and time.monotonic() < deadline, (
                            child, provider_log.read_text() if provider_log.exists() else "",
                        )
                        time.sleep(0.08)
                print("Leader takeover Iroh passed: populated observation, checkpoint replay, integration and background Explore")
                return
        else:
            worker(desktop_attempt, "cancel", cancel_request, 202)
            (workspace / "release-desktop").touch()
            wait_slices(lambda items: items["desktop-slice"]["slice"]["state"] == "interrupted")

    # Restart after pause and cancel settle, before resuming or retrying.
    with iroh_host(probe, library, database, plan_env=env) as (call, startup):
        # Resume keeps the same attempt, worktree and partial edit. Retry
        # requeues a fresh attempt ID after cancellation.
        if lifecycle:
            (workspace / "release-api").touch()
            deadline = time.monotonic() + 20
            while True:
                snapshot = lifecycle_state()
                if snapshot["resume_required"]:
                    break
                assert time.monotonic() < deadline, snapshot
                time.sleep(0.05)
            assert snapshot["phase"] == "build", snapshot
            resume = {"request_id": resume_request}
            expect(call(payload("POST", f"{prefix}/resume-all", resume)), 202)
            expect(call(payload("POST", f"{prefix}/resume-all", resume)), 200)
            assert slices_of()["desktop-slice"]["slice"]["error_code"] == "user_cancelled"
        else:
            worker(api_attempt, "resume", resume_request, 202)
            worker(api_attempt, "resume", resume_request, 200)
        worker(desktop_attempt, "retry", retry_cancel_request, 202)
        worker(desktop_attempt, "retry", retry_cancel_request, 200)

        def all_integrated(items):
            return all(
                items[name]["slice"]["state"] == "integrated"
                for name in ("api-slice", "desktop-slice", "acceptance-slice")
            )

        slices = wait_slices(all_integrated)
        assert slices["api-slice"]["slice"]["attempt_id"] == api_attempt, slices
        desktop_retry = slices["desktop-slice"]["slice"]["attempt_id"]
        assert uuid_text(desktop_retry) and desktop_retry != desktop_attempt, slices
        assert prompt_counts()["worker:api-slice"] == 2, prompt_counts()
        assert prompt_counts()["worker:desktop-slice"] == 2, prompt_counts()
        assert prompt_counts()["worker:acceptance-slice"] == 1, prompt_counts()
        assert git(home, "rev-parse", "HEAD", cwd=api) == api_base
        assert git(home, "rev-parse", "HEAD", cwd=desktop) == desktop_base

        # First Verify requests changes and cannot authorize Merge.
        def first_review():
            deadline = time.monotonic() + 45
            while True:
                snapshot = expect(call(payload("GET", f"{prefix}/verify")), 200)
                if snapshot and snapshot["phase"] in {
                    "changes_requested", "in_review", "verify_blocked",
                }:
                    return snapshot
                assert time.monotonic() < deadline, (snapshot, slices_of())
                time.sleep(0.05)

        verified = first_review()
        assert verified["phase"] == "changes_requested", verified
        assert verified["review"]["verdict_receipt"] == {"verdict": "findings", "findings": [{
            "project_id": ids[0], "summary": "Add the repair marker.", "evidence": "The repair marker is missing.",
        }]}, verified
        first_review_id = verified["review"]["review_id"]
        assert uuid_text(first_review_id), verified
        assert prompt_counts() == Counter({
            "plan": 1, "specify": 1, "verify": 1,
            "worker:api-slice": 2, "worker:desktop-slice": 2,
            "worker:acceptance-slice": 1,
        }) + lifecycle_prompts, prompt_counts()
        stale = expect(call(payload("POST", f"{prefix}/merge", {
            "request_id": stale_merge_request,
            "review_id": first_review_id,
        })), 409)
        assert stale == {"code": "stale_state"}, stale

        # Append an explicit repair slice and replay/refuse its commands.
        repair_slices = [{
            "id": "repair-slice",
            "title": "Repair marker",
            "project_id": ids[0],
            "requires": ["acceptance-slice"],
            "reference_ids": [],
        }]
        stale_repair = expect(call(payload("POST", f"{prefix}/verify/repair", {
            "request_id": stale_repair_request,
            "review_id": missing_review,
            "slices": repair_slices,
        })), 409)
        assert stale_repair == {"code": "stale_state"}, stale_repair
        repair_body = {
            "request_id": repair_request,
            "review_id": first_review_id,
            "slices": repair_slices,
        }
        repair_ack = expect(call(payload("POST", f"{prefix}/verify/repair", repair_body)), 202)
        assert repair_ack == {"request_id": repair_request}, repair_ack
        assert expect(call(payload("POST", f"{prefix}/verify/repair", repair_body)), 200) == repair_ack
        conflict = expect(call(payload("POST", f"{prefix}/verify/repair", {
            **repair_body,
            "slices": [{**repair_slices[0], "title": "Different repair"}],
        })), 409)
        assert conflict == {"code": "idempotency_conflict"}, conflict
        conflict = expect(call(payload("POST", f"{prefix}/verify/repair", {
            "request_id": repair_conflict_request,
            "review_id": first_review_id,
        })), 400)
        assert conflict == {"code": "invalid_request"}, conflict

        slices = wait_slices(lambda items: "repair-slice" in items)
        assert slices["repair-slice"]["slice"]["project_id"] == ids[0], slices
        wait_log("worker:repair-slice")

        def second_review():
            deadline = time.monotonic() + 45
            while True:
                snapshot = expect(call(payload("GET", f"{prefix}/verify")), 200)
                review = snapshot.get("review") if snapshot else None
                if (snapshot and snapshot["phase"] == "in_review" and review
                        and review["review_id"] != first_review_id):
                    return snapshot
                assert time.monotonic() < deadline, (snapshot, slices_of())
                time.sleep(0.05)

        verified = second_review()
        second_review_id = verified["review"]["review_id"]
        assert uuid_text(second_review_id) and second_review_id != first_review_id, verified
        assert "passed" in json.dumps(verified["review"]["verdict"]), verified
        assert verified["review"]["verdict_receipt"] == {
            "verdict": "passed", "summary": "Both Projects pass after repair.",
        }, verified
        slices = wait_slices(lambda items: all(
            items[name]["slice"]["state"] == "integrated"
            for name in ("api-slice", "desktop-slice", "acceptance-slice", "repair-slice")
        ))
        assert prompt_counts() == Counter({
            "plan": 1, "specify": 1, "verify": 2,
            "worker:api-slice": 2, "worker:desktop-slice": 2,
            "worker:acceptance-slice": 1, "worker:repair-slice": 1,
        }) + lifecycle_prompts, prompt_counts()
        assert len((workspace / "review-prompt").read_text().splitlines()) == 2

        # Fresh review approves Merge to Done; exact replays stay quiet.
        merge_body = {"request_id": merge_request, "review_id": second_review_id}
        assert expect(call(payload("POST", f"{prefix}/merge", merge_body)), 202) == {
            "request_id": merge_request,
        }
        deadline = time.monotonic() + 45
        while True:
            done = expect(call(payload("GET", f"{prefix}/merge")), 200)
            if done and done["phase"] == "done":
                break
            assert time.monotonic() < deadline, (done, slices_of())
            time.sleep(0.05)
        assert done["review_id"] == second_review_id, done
        assert [item["project_id"] for item in done["merged"]] == canonical_ids, done
        assert expect(call(payload("GET", f"{prefix}/verify")), 200)["phase"] == "done"

        worker(desktop_attempt, "cancel", cancel_request, 200)
        worker(desktop_attempt, "retry", retry_cancel_request, 200)
        if lifecycle:
            state = lifecycle_state()
            assert state["phase"] == "done" and state["review_id"] == second_review_id, state
            assert not state["resume_required"], state
            assert (api / "REPLACEMENT.md").read_text() == "replacement-slice\n"
            expect(call(payload("POST", f"{prefix}/resume-all", resume)), 200)
        else:
            worker(api_attempt, "pause", pause_request, 200)
            worker(api_attempt, "resume", resume_request, 200)
        permission("ask_for_approval", restrict_request, 200)
        permission("accept_edits", accept_request, 200)
        permission("full_access", full_request, 200)
        assert expect(call(payload("POST", f"{prefix}/verify/repair", repair_body)), 200) == repair_ack
        assert expect(call(payload("POST", f"{prefix}/merge", merge_body)), 200) == {
            "request_id": merge_request,
        }
        assert prompt_counts() == Counter({
            "plan": 1, "specify": 1, "verify": 2,
            "worker:api-slice": 2, "worker:desktop-slice": 2,
            "worker:acceptance-slice": 1, "worker:repair-slice": 1,
        }) + lifecycle_prompts, prompt_counts()

        assert (api / "RESULT.md").read_text() == "api-slice\n"
        assert (api / "ACCEPTANCE.md").read_text() == "checked\n"
        assert (api / "REPAIR.md").read_text() == "repair-slice\n"
        assert (desktop / "RESULT.md").read_text() == "desktop-slice\n"
        assert not (api / "SPEC.md").exists()
        assert (api / "PARTIAL.md").read_text() == "partial\n"
        assert git(home, "rev-parse", "HEAD", cwd=api) != api_base
        assert git(home, "rev-parse", "HEAD", cwd=desktop) != desktop_base

    if lifecycle:
        print("Mission-lifecycle Iroh passed: Cancel, Save, recovery, adjustment, crash/Resume All, and Merge to Done")
    else:
        print(
            "Mission-recovery Iroh passed: restricted mode, pause/resume, cancel/retry, "
            "changes-requested repair, fresh review and Merge to Done"
        )


def check_restricted_delivery(call, restart_restricted, payload, expect, prefix, api, desktop, workspace):
    def get(route):
        return expect(call(payload("GET", f"{prefix}/{route}")), 200)

    def wait(read, ready):
        deadline = time.monotonic() + 20
        while True:
            value = read()
            if ready(value):
                return value
            assert time.monotonic() < deadline, value
            time.sleep(0.08)

    def history():
        return get("workers/permissions")["entries"]

    def answer(row, decision):
        path = f"{prefix}/workers/{row['attempt_id']}/permissions/{row['permission_id']}"
        body = {"request_id": str(uuid.uuid4()), "decision": decision}
        assert expect(call(payload("POST", path, body)), 202) == {"request_id": body["request_id"]}
        assert expect(call(payload("POST", path, body)), 200) == {"request_id": body["request_id"]}

    def pending(path, attempt=None, *, tool=None):
        def find(rows):
            return next((row for row in rows if (path is None or row["path"] == path)
                         and (tool is None or row["tool"] == tool)
                         and row["status"] == "pending"
                         and (attempt is None or row["attempt_id"] == attempt)), None)

        return find(wait(history, find))

    def control(row, command):
        path = f"{prefix}/workers/{row['attempt_id']}/{command}"
        body = {"request_id": str(uuid.uuid4())}
        expect(call(payload("POST", path, body)), 202)

    def check_absent(row):
        assert not (workspace / "worker-worktrees" / row["attempt_id"] / row["path"]).exists()

    old = pending("RESULT.md")
    check_absent(old)
    desktop_old = pending("DENIED.md") if desktop is not None else None
    if desktop_old is not None:
        check_absent(desktop_old)
    call = restart_restricted()
    assert {row["status"] for row in history()} == {"expired"}
    stale_path = f"{prefix}/workers/{old['attempt_id']}/permissions/{old['permission_id']}"
    assert expect(call(payload("POST", stale_path, {
        "request_id": str(uuid.uuid4()), "decision": "allow",
    })), 409) == {"code": "stale_state"}
    if desktop_old is None:
        resume = {"request_id": str(uuid.uuid4())}
        expect(call(payload("POST", f"{prefix}/resume-all", resume)), 202)
        expect(call(payload("POST", f"{prefix}/resume-all", resume)), 200)
    else:
        control(old, "resume")
        control(desktop_old, "cancel")
        control(desktop_old, "retry")
        denied = pending("DENIED.md")
        assert denied["attempt_id"] != desktop_old["attempt_id"]
        retired_path = f"{prefix}/workers/{desktop_old['attempt_id']}/permissions/{desktop_old['permission_id']}"
        assert expect(call(payload("POST", retired_path, {
            "request_id": str(uuid.uuid4()), "decision": "allow",
        })), 409) == {"code": "stale_state"}
        check_absent(denied)
        answer(denied, "deny")
    resumed = pending("RESULT.md", old["attempt_id"])
    assert resumed["attempt_id"] == old["attempt_id"]
    assert resumed["generation"] == old["generation"] + 1
    assert resumed["permission_id"] != old["permission_id"]
    answer(resumed, "allow")

    if desktop_old is not None:
        answer(pending("RESULT.md", denied["attempt_id"]), "allow")
    else:
        edit = pending("RESULT.md", resumed["attempt_id"])
        assert edit["permission_id"] != resumed["permission_id"]
        assert edit["generation"] == resumed["generation"]
        worktree_file = workspace / "worker-worktrees" / edit["attempt_id"] / "RESULT.md"
        assert worktree_file.read_text() == "guarded\n"
        answer(edit, "allow")
        hashline = pending("RESULT.md", resumed["attempt_id"], tool="hashline_edit")
        assert hashline["permission_id"] != edit["permission_id"]
        assert worktree_file.read_text() == "approved structured edit\n"
        answer(hashline, "allow")
        canonical_edit = pending("RESULT.md", resumed["attempt_id"], tool="edit")
        assert worktree_file.read_text() == "approved hashline edit\n"
        answer(canonical_edit, "allow")
        canonical_write = pending("CANONICAL.md", resumed["attempt_id"], tool="write")
        check_absent(canonical_write)
        answer(canonical_write, "allow")
        canonical_patch = pending(None, resumed["attempt_id"], tool="apply_patch")
        assert json.loads(canonical_patch["path"]) == ["CANONICAL-PATCH.md"], canonical_patch
        assert not (worktree_file.parent / "CANONICAL-PATCH.md").exists()
        answer(canonical_patch, "allow")
        patch = pending(None, resumed["attempt_id"], tool="workspace.apply_patch")
        assert set(json.loads(patch["path"])) == {"MOVE-ME.md", "MOVED.md", "DELETE-ME.md"}
        assert (worktree_file.parent / "MOVE-ME.md").exists()
        assert (worktree_file.parent / "DELETE-ME.md").exists()
        assert not (worktree_file.parent / "MOVED.md").exists()
        answer(patch, "allow")
        denied_bash = pending(None, resumed["attempt_id"], tool="bash")
        assert not (worktree_file.parent / "BASH-DENIED.md").exists()
        answer(denied_bash, "deny")
        allowed_bash = pending(None, resumed["attempt_id"], tool="bash")
        assert allowed_bash["permission_id"] != denied_bash["permission_id"]
        assert not (worktree_file.parent / "BASH-APPROVED.md").exists()
        answer(allowed_bash, "allow")
    answer(pending("ACCEPTANCE.md"), "allow")
    wait(lambda: get("work-slices"), lambda items: all(
        entry["slice"]["state"] == "integrated" for entry in items
    ))
    verified = wait(lambda: get("verify"), lambda item: item and item["phase"] == "in_review")
    body = {"request_id": str(uuid.uuid4()), "review_id": verified["review"]["review_id"]}
    expect(call(payload("POST", f"{prefix}/merge", body)), 202)
    wait(lambda: get("merge"), lambda item: item and item["phase"] == "done")
    entries = history()
    statuses = {"expired", "denied", "consumed"}
    assert {row["status"] for row in entries} == statuses, entries
    assert all("args_json" not in row for row in entries)
    expected = "approved canonical edit\n" if desktop is None else "guarded\n"
    assert (api / "RESULT.md").read_text() == expected
    assert (api / "ACCEPTANCE.md").read_text() == "guarded\n"
    if desktop is None:
        assert (api / "MOVED.md").read_text() == "after move\n"
        assert not (api / "MOVE-ME.md").exists()
        assert not (api / "DELETE-ME.md").exists()
        assert len(entries) == 11, entries
        assert (api / "CANONICAL.md").read_text() == "approved write\n"
        assert (api / "CANONICAL-PATCH.md").read_text() == "approved canonical patch\n"
        assert not (api / "FOREIGN.md").exists()
        assert (api / "BASH-APPROVED.md").read_text() == "approved shell\n"
        assert not (api / "BASH-DENIED.md").exists()
        print("Single-Project Restricted Worker Iroh passed: crash, Resume All, fresh consent, and Merge to Done")
    else:
        assert (desktop / "RESULT.md").read_text() == "guarded\n"
        assert not (desktop / "DENIED.md").exists()
        print("Restricted Worker Iroh passed: confinement, public Allow/Deny, fresh generation, history, and Merge to Done")


def run_mission_recovery(host, probe, library, root, *, restricted=False, lifecycle=False,
                         single_project=False, leader_takeover=False):
    home = root / "mission-recovery-home"
    home.mkdir()
    baseline = root / "mission-recovery-baseline"
    with RustHost(host, baseline):
        pass
    database = copy_store(baseline, root / "blood-mission-recovery") / DB_FILE
    check_mission_recovery(probe, library, database, home, restricted=restricted, lifecycle=lifecycle,
                           single_project=single_project, leader_takeover=leader_takeover)

def uuid_text(value):
    return (
        isinstance(value, str)
        and len(value) == 36
        and value[8] == "-"
        and value[13] == "-"
        and value[18] == "-"
        and value[23] == "-"
        and value[14] == "4"
    )


def run_plan_to_delivery(host, probe, library, root, *, agent_configuration=False, toolkits=False):
    home = root / "plan-delivery-home"
    home.mkdir()
    baseline = root / "plan-delivery-baseline"
    with RustHost(host, baseline):
        pass
    database = copy_store(baseline, root / "blood-plan-delivery") / DB_FILE
    check_plan_to_delivery(probe, library, database, home, agent_configuration=agent_configuration, toolkits=toolkits)


if __name__ == "__main__":
    arguments = sys.argv[1:]
    single_project = bool(arguments and arguments[0] == "--restricted-single")
    restricted = single_project or bool(arguments and arguments[0] == "--restricted")
    lifecycle = bool(arguments and arguments[0] == "--lifecycle")
    leader_takeover = bool(arguments and arguments[0] == "--leader-takeover")
    recovery = restricted or lifecycle or leader_takeover or bool(arguments and arguments[0] == "--recovery")
    agent_configuration = bool(arguments and arguments[0] == "--agent-configuration")
    toolkits = bool(arguments and arguments[0] == "--toolkits")
    if recovery or agent_configuration or toolkits:
        arguments = arguments[1:]
    if len(arguments) != 3:
        raise SystemExit(
            "usage: plan_to_delivery.py [--recovery|--restricted|--restricted-single|--lifecycle|--leader-takeover|--agent-configuration|--toolkits] HOST_BINARY PROBE_BINARY LIBHOST_BLOOD_SO"
        )
    host, probe, library = (Path(value).resolve() for value in arguments)
    prefix = "sakti-mission-recovery-e2e-" if recovery else "sakti-plan-delivery-e2e-"
    with TemporaryDirectory(prefix=prefix) as root:
        if recovery:
            run_mission_recovery(host, probe, library, Path(root), restricted=restricted, lifecycle=lifecycle,
                                 single_project=single_project, leader_takeover=leader_takeover)
        else:
            run_plan_to_delivery(host, probe, library, Path(root), agent_configuration=agent_configuration, toolkits=toolkits)
