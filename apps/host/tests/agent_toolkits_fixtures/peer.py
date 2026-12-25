"""Deterministic restricted ACP peer. Reuse session IDs to exercise Host bindings."""
import json
import os
from pathlib import Path
import sys
import socket
import time
import tomllib
import traceback
import xml.etree.ElementTree as ET

home = Path(os.environ["VIBE_HOME"])
root = home.parent.parent
def record_failure(kind, error, frames):
    with (root / "peer-error").open("a") as log:
        traceback.print_exception(kind, error, frames, file=log)
    sys.__excepthook__(kind, error, frames)

sys.excepthook = record_failure
config = tomllib.loads((home / "config.toml").read_text())
assert config["disabled_tools"] == ["*"] and config["enabled_tools"] == ["re:^$"]
assert not config["enable_mcp"] and not config["enable_connectors"]
assert os.environ["VIBE_ENABLE_MCP"] == os.environ["VIBE_ENABLE_CONNECTORS"] == "false"
assert json.loads(os.environ["VIBE_DISABLED_TOOLS"]) == ["*"]
assert "worktrees" not in Path.cwd().parts
session = "same-session"
role_case = (root / "role-proof").is_file()
codemode = os.environ.get("SAKTI_VIBE_CODEMODE_ONLY") == "1"
settings = {"model": "small", "thinking": "low"}


def options():
    return [{"id": key, "name": key, "type": "select", "currentValue": settings[key],
             "options": [{"name": v, "value": v} for v in allowed]}
            for key, allowed in (("model", ["small", "large"]), ("thinking", ["low", "high"]))]

seq = 0
other = "e17a5389-54db-437b-aebf-72435fd42f44"


def send(**fields):
    print(json.dumps({"jsonrpc": "2.0", **fields}), flush=True)


def rpc(method, params, error=None):
    global seq
    seq += 1
    send(id=f"peer-{seq}", method=method, params=params)
    response = json.loads(sys.stdin.readline())
    assert response["id"] == f"peer-{seq}"
    if error is not None:
        assert response["error"]["code"] == error, response
    else:
        return response["result"]


def probe():
    assert rpc("session/request_permission", {"sessionId": session})["outcome"]["outcome"] == "cancelled"
    for method in ["fs/read_text_file", "fs/write_text_file", "terminal/create", "tools/call"]:
        rpc(method, {"sessionId": session}, -32601)


def propose(current, tools, invoke):
    name = "propose_mission_references"
    names = {tool["name"] for tool in tools}
    expected = {name, "propose_specification", "tool_search", "tool_call"}
    if current == "refs-replace":
        expected.update({"request_build_approval", "explore", "delegate_subagent"})
    assert names == expected
    schema = next(t["inputSchema"] for t in tools if t["name"] == name)
    assert schema["required"] == ["references"] and not schema["additionalProperties"]
    assert schema["properties"]["references"]["maxItems"] == 8
    item = {
        "id": "workflow", "purpose": "acceptance_criteria", "audience_project_ids": [],
        "source": {"kind": "project", "project_id": "33333333-3333-4333-8333-333333333333",
                   "path": "source.txt"},
        "input": {"kind": "worktree"},
    }
    if current == "refs-missing":
        item["source"]["path"] = "missing.txt"
    for invalid in [
        dict(item, source=dict(item["source"], project_id=other)),
        dict(item, source=dict(item["source"], path="../escape")),
        dict(item, audience_project_ids=[other]),
        dict(item, input={"kind": "git", "commit": "main"}),
        dict(item, input={"kind": "text", "text": "wrong source"}),
        dict(item, input={"kind": "worktree", "root": "/not-allowed"}),
        dict(item, approved=True),
    ]:
        invoke({"references": [invalid]}, -32602, name=name)
    for invalid in [{"references": [item, item]}, {"references": [item] * 9},
                    {"mission_id": other, "references": [item]},
                    {"expected_revision": 0, "references": [item]}]:
        invoke(invalid, -32602, name=name)
    if current == "refs-invalid":
        return
    args = {"references": [item]}
    if current == "refs-replace":
        args = {"references": [dict(item, source={"kind": "mission", "name": "plan.md"},
                                    input={"kind": "text", "text": "Only in preview."})]}
    ack = invoke(args, name=name)
    assert ack == {"pendingTurnCompletion": True, "requiresHumanApproval": True}
    assert invoke({"name": name, "arguments": args}, name="tool_call") == ack
    invoke({"references": []}, -32602, name=name)
    invoke({"revision": 1}, -32602, name="request_build_approval")
    invoke(args, -32602, name=name, binding="wrong")
    if current == "refs-fail":
        sys.exit(7)
    if current in ("refs-first", "refs-stale", "refs-cancel"):
        (root / f"reached-{current}").touch()
        end = time.monotonic() + 18
        while (root / f"hold-{current}").exists():
            assert time.monotonic() < end
            time.sleep(0.02)
        if current == "refs-stale":
            invoke(args, -32602, name=name)


def staged(meta, current):
    auth = {"sessionId": session, "binding": meta["binding"]}
    rpc(meta["list"], dict(auth, sessionId="other"), -32602)
    rpc(meta["list"], dict(auth, binding="wrong"), -32602)
    last = root / "last-binding"
    if last.exists():
        rpc(meta["list"], dict(auth, binding=last.read_text()), -32602)
    last.write_text(meta["binding"])
    listing = rpc(meta["list"], auth)
    tool = listing["tools"][0]
    name = tool["name"]
    assert tool["inputSchema"]["additionalProperties"] is False

    def invoke(arguments, error=None, **extra):
        return rpc(meta["call"], {**auth, "name": name, "arguments": arguments, **extra}, error)

    if current.startswith("refs-"):
        return propose(current, listing["tools"], invoke)
    expected = {"explore", "delegate_subagent", "tool_search", "tool_call"}
    expected.update({"create_mission", "list_missions", "get_mission"} if current.startswith("plan-")
                    else {"request_build_approval", "propose_mission_references", "propose_specification"})
    assert {t["name"] for t in listing["tools"]} == expected
    assert invoke({"query":"repair"},name="tool_search") == {"tools":[]}
    invoke({"name":"complete_task","arguments":{"report":"x"}},-32602,name="tool_call")
    invoke({"name":"tool_call","arguments":{}},-32602,name="tool_call")
    if current.startswith("plan-"):
        assert name == "create_mission"
        invoke({"references": []}, -32602, name="propose_mission_references")
        assert invoke({},name="list_missions")["missions"] == []
        invoke({"mission_id":other},-32602,name="get_mission")
        assert "root_path" not in json.dumps(listing)
        project, = listing["projects"]
        args = {
            "brief": {"title": "Scoped draft", "objective": "Update the API.",
                      "constraints": [], "acceptance_criteria": ["One response."],
                      "exploration_ids": []},
            "projects": [{"project_id": project["project_id"], "base_branch": "refs/heads/main"}],
            "leader_selection": None,
        }
        if current == "plan-stage":
            assert listing["exploration_id"]
            args["brief"]["exploration_ids"] = [listing["exploration_id"]]
            excluded = (root / "excluded").read_text()
            invoke(dict(args, projects=[dict(args["projects"][0], project_id=excluded)]), -32602)
            query = {"project_ids":[project["project_id"]],"question":"source",
                     "title":"Trace source", "handoff":"Find the committed marker."}
            invoke(dict(query,project_ids=[excluded]), -32602, name="explore")
            evidence = invoke(query, name="explore")
            assert evidence["status"] == "completed", evidence
            assert evidence["findings"] == "Found the committed source."
            assert evidence["projects"][0]["project_id"] == project["project_id"]
            assert invoke(query, name="explore") == evidence
            task = {"preset":"general", "project_ids":[], "question":"Compare these tradeoffs.",
                    "title":"Independent assessment", "handoff":"Prefer a small change."}
            invoke(dict(task, preset="unknown"), -32602, name="delegate_subagent")
            invoke(dict(task, preset="explore"), -32602, name="delegate_subagent")
            delegated = invoke(task, name="delegate_subagent")
            assert delegated["preset"] == "general" and delegated["status"] == "completed", delegated
            assert delegated["findings"] == "The smaller change is easier to review."
        invoke({"revision": 1}, -32602, name="request_build_approval")
        invoke(dict(args, origin_request_id=other), -32602)
        invoke(dict(args, projects=[dict(args["projects"][0], project_id=other)]), -32602)
        for ref in ["main", "refs/tags/main", "refs/heads/../main"]:
            invoke(dict(args, projects=[dict(args["projects"][0], base_branch=ref)]), -32602)
        invoke(dict(args, brief=dict(args["brief"], exploration_ids=[other])), -32602)
        if current == "plan-invalid":
            return
    else:
        assert name == "request_build_approval"
        revision = tool["inputSchema"]["properties"]["revision"]["const"]
        args = {"revision": revision}
        invoke({}, -32602, name="create_mission")
        invoke({"revision": revision + 1}, -32602)
        invoke(dict(args, mission_id=other), -32602)
        invoke(dict(args, dag=[]), -32602)
        invoke(args, -32602, role="plan")
    outcome = invoke(args)
    assert outcome == {"pendingTurnCompletion": True, "requiresHumanApproval": True}
    assert invoke(args) == outcome
    assert invoke({"name":name,"arguments":args},name="tool_call") == outcome
    if current.startswith("plan-"):
        invoke(dict(args, brief=dict(args["brief"], title="Replacement")), -32602)
    if current == "plan-fail":
        sys.exit(7)
    if current in ["plan-stage", "cancel", "stale"]:
        (root / f"reached-{current}").touch()
        end = time.monotonic() + 18
        while (root / f"hold-{current}").exists():
            assert time.monotonic() < end
            time.sleep(0.02)
        if current == "stale":
            invoke(args, -32602)


def workflow_rpc(method, params, rejected=False):
    path = Path(os.environ["PYTHONPATH"]) / "mcp"
    with socket.socket(socket.AF_UNIX) as peer:
        peer.connect(str(path))
        with peer.makefile("rwb") as stream:
            def request(**frame):
                stream.write((json.dumps({"jsonrpc": "2.0", **frame}) + "\n").encode())
                stream.flush()
                if "id" in frame:
                    return json.loads(stream.readline())
            assert request(id=1, method="initialize", params={"protocolVersion": "2025-06-18"})["id"] == 1
            request(method="notifications/initialized")
            reply = request(id=2, method=method, params=params)
            if rejected:
                assert reply["error"]["code"] == -32602
                return None
            return reply["result"]


def script(code):
    result = workflow_rpc("tools/call", {
        "name": "sakti_codemode",
        "arguments": {"code": code},
    })
    assert not result["isError"], result
    return result["content"][0]["text"]


def wait_at(current):
    hold = root / f"hold-{current}"
    if hold.exists():
        (root / f"reached-{current}").touch()
        end = time.monotonic() + 18
        while hold.exists():
            assert time.monotonic() < end
            time.sleep(0.02)


def specify(current):
    if current == "spec-draft":
        result = script('return await specify.propose({markdown:"Structured draft.",projects:[]});')
        assert "staged" in result, result
        return "Let's discuss the spec."
    action, _, project = current.partition(":")
    if action in ("cancel", "stale", "review", "repeat", "current"):
        project = project or "33333333-3333-4333-8333-333333333333"
        revision = 2 if current == "current" else 1
        code = """const {providers} = await provider.list({});
          const p = providers.find(p => p.id === "mistral-vibe");
          if (!p) throw Error("Vibe provider not available in fixture: " + JSON.stringify(providers));
          const agent = {agent_id:p.id, model:p.models[0]?.id ?? null, options:{}};
          const project_id = PROJECT;
          const slice = {id:"api",kind:"work_slice",title:"Build API",project_id,agent,depends_on:[]};
          const freeze = {id:"freeze",kind:"contract_freeze",title:"Freeze API",project_id,
                          summary:"Freeze the API schema",agent,depends_on:[]};
          const verify = id => ({id:"verify",kind:"verify",title:"Verify API",agent,depends_on:[id]});
          const input = {revision:REVISION,modes:{
            seq:{builder:agent,steps:[{id:"api",kind:"todo",title:"Build API"},verify("api")]},
            dag:{steps:[slice,verify("api")]},
            max:{steps:[freeze,{...slice,depends_on:["freeze"]},verify("api")]},
            coverage:{seq:{api:["schema","api"]},dag:{api:["schema","api"]},max:{freeze:["schema"],api:["api"]}}
          }};
          input.modes.coverage.dag.api.reverse();
          const invalid = await specify.submit(input);
          if (invalid.error !== "deliverable_prerequisite_unsatisfied" || invalid.requires !== "schema")
            throw Error("Expected an actionable coverage rejection: " + JSON.stringify(invalid));
          input.modes.coverage.dag.api.reverse();
          return await specify.submit(input);"""
        result = script(code.replace("PROJECT", json.dumps(project)).replace("REVISION", str(revision)))
        assert "staged" in result, result
        if action == "review":
            assert "contract_freeze_check_required" in result, result
            assert "specify.propose" in result, result
        wait_at(action)
        return "Orchestration submitted."
    if current == "recover-build":
        result = script("return await build.retry_preparation({});")
        assert "queued" in result, result
        return "The Host queued the preparation retry."
    if current.startswith("refs-"):
        item = {
            "id": "workflow", "purpose": "acceptance_criteria", "audience_project_ids": [],
            "source": {"kind": "project", "project_id": "33333333-3333-4333-8333-333333333333",
                       "path": "missing.txt" if current == "refs-missing" else "source.txt"},
            "input": {"kind": "worktree"},
        }
        if current == "refs-replace":
            item["source"] = {"kind": "mission", "name": "plan.md"}
            item["input"] = {"kind": "text", "text": "Only in preview."}
        if current == "refs-invalid":
            item["source"]["project_id"] = other
            code = """try { await specify.propose(ARGS); }
                      catch (_) { return 'rejected'; }
                      throw Error('Invalid reference accepted');"""
        else:
            code = "return await specify.propose(ARGS);"
        result = script(code.replace("ARGS", json.dumps({"references": [item]})))
        if current == "refs-invalid":
            assert "rejected" in result, result
        else:
            assert "staged" in result, result
        if current == "refs-fail":
            sys.exit(7)
        wait_at(current)
        return "Pending."
    return "Which API response should change?"


def captain(current):
    if current == "plan-indexed":
        result = script("""const {text} = await codedb.explain({name:"IndexFixture"});
            const source = await read({path:"indexed.ts"});
            if (!text.includes("function IndexFixture") || !source.content.includes("IndexFixture"))
                throw Error("missing current checkout evidence");
            return "Indexed checkout inspected";""")
        assert "Indexed checkout inspected" in result, result
        return "Indexed checkout inspected."
    if not current.startswith("plan-"):
        return "Which API response should change?"
    if current == "plan-stage":
        script("""const {projects} = await project.list({});
            const [first] = projects;
            const explore = await subagent.run({
                preset:"explore", projects:[first.project_id], task:"source", title:"Trace source"
            });
            if (!explore.summary.includes("working tree")) throw Error(explore.summary);
            const general = await subagent.run({
                preset:"general", task:"Compare these tradeoffs.", title:"Independent assessment"
            });
            if (!general.summary.includes("easier to review")) throw Error(general.summary);
            return "Children completed";""")
    code = """const {projects} = await project.list({});
        const result = await mission.propose({
            brief: {
                title:"Scoped draft", objective:"Update the API.", constraints:[],
                acceptance_criteria:["One response."], exploration_ids:[]
            },
            projects:[{project_id:PROJECT, base_branch:"refs/heads/main"}],
            leader_selection:null
        });
        if (Boolean(result.staged) !== VALID) throw Error(JSON.stringify(result));
        return result;"""
    valid = current != "plan-invalid"
    script(code.replace("PROJECT", "projects[0].project_id" if valid else json.dumps(other))
                .replace("VALID", json.dumps(valid)))
    if current == "plan-fail":
        sys.exit(7)
    wait_at(current)
    return "Review requested."


onboarding = Path.cwd().name.startswith("onboarding-")
draft_tool = "propose_onboarding_setup"


for line in sys.stdin:
    req = json.loads(line)
    method, p = req["method"], req["params"]
    if method == "initialize":
        assert p["clientCapabilities"] == {}
        result = {"protocolVersion": 1,
                  "agentInfo": {"name": "@mistralai/mistral-vibe", "version": "3.2.1"},
                  "agentCapabilities": {"_meta": {"saktiTools": 1}}}
        # Only the Plan adapter lacks the transport. The subsequent Proposal
        # adapter advertises it, but must not receive any role grant.
        if onboarding or ((root / "legacy").exists() and Path.cwd().name == "plan-cwd"
                or (root / "legacy-specify").exists() and Path.cwd().name.startswith("specify-runtime")):
            result.pop("agentCapabilities")
    elif method == "_auth/status":
        result = {"authenticated": True, "configError": None}
    elif method == "session/new":
        assert p == {"cwd": os.getcwd(), "mcpServers": []}
        if codemode and not any((root / name).exists() for name in ("legacy", "legacy-specify")):
            workflow_rpc("_sakti/ready", {"names": ["sakti_codemode"]})
        elif not codemode:
            rpc("_sakti/tools/list", {"sessionId": session}, -32601)
        result = {"sessionId": session}
        if onboarding:
            assert os.environ["SAKTI_VIBE_WORKFLOW_BRIDGE"] == "1"
            tools = json.loads((Path(os.environ["PYTHONPATH"]) / "tools.json").read_text())
            onboarding_tools = [tool["name"] for tool in tools]
            assert onboarding_tools[0] == "inspect_project"
            assert len(onboarding_tools) in [1, 2]
            workflow_rpc("_sakti/ready", {"names": onboarding_tools})
        if role_case or (root / "orchestration-provider").is_file():
            if role_case:
                assert not any(Path.cwd().iterdir())
            result["configOptions"] = options()
    elif method == "session/set_config_option" and role_case:
        assert p["sessionId"] == session and p["configId"] in settings
        settings[p["configId"]] = p["value"]
        result = {"configOptions": options()}
    elif method == "session/prompt":
        assert p["sessionId"] == session
        if not codemode:
            probe()
        blocks = p["prompt"]
        first = blocks[0]["text"]
        if first.startswith(("<sakti_", "<user_message>")):
            envelope = ET.fromstring("<prompt>" + first + "</prompt>")
            instructions = envelope.findtext("sakti_instructions", "")
            history = json.loads(envelope.findtext("sakti_completed_history", "[]"))
            current = envelope.findtext("user_message")
            assert current is not None
        elif len(blocks) == 1:
            current, instructions, history = first, "", []
        else:
            current = json.loads(blocks[-1]["text"].split(": ", 1)[1])
            instructions = first
            history = json.loads(blocks[1]["text"].split(": ", 1)[1])
        if codemode and role_case and Path.cwd().name == "plan-cwd":
            if current == "first":
                assert history == [] and settings == {"model": "large", "thinking": "high"}
                result = script('return await skill.read({name:"plan-fixture"});')
                assert "Example skill" in result, result
            elif current == "custom-model":
                assert settings["model"] == "hosted/custom"
            else:
                assert current == "next" and settings == {"model": "small", "thinking": "low"}
                assert history == [{"user": "first", "assistant": "large:high"}]
            text = settings["model"] + ":" + settings["thinking"]
        elif codemode and Path.cwd().name.startswith("specify-runtime"):
            text = specify(current)
        elif codemode and Path.cwd().name == "plan-cwd":
            text = captain(current)
        elif codemode and Path.cwd().name.startswith("subagent-"):
            if current == "source":
                result = script('return await read({path:"source.txt"});')
                assert "uncommitted" in result, result
                wait_at("explore-child")
                text = "Found source.txt in the working tree."
            else:
                assert current == "Compare these tradeoffs."
                text = "The smaller change is easier to review."
        elif "Sakti's Project Onboarding agent" in instructions:
            assert "Research first" in instructions
            assert Path.cwd().name.startswith("onboarding-")
            assert not any(Path.cwd().iterdir())
            assert "Sakti tools: none" not in instructions
            if current.startswith("Investigate"):
                listing = workflow_rpc("tools/call", {"name": "inspect_project", "arguments": {}})["structuredContent"]
                assert any(entry["name"] == "source.txt" for entry in listing["entries"])
                workflow_rpc("tools/call", {"name": "onboarding_ready", "arguments": {}}, rejected=True)
                text = "The Project has a source.txt file. Is that the setup scope?"
            elif current == "Yes, that is the project.":
                assert onboarding_tools == ["inspect_project"]
                text = "Which check command should I use? I recommend tdd for Build."
            elif current.startswith("I confirm"):
                assert onboarding_tools == ["inspect_project", "onboarding_ready"]
                workflow_rpc("tools/call", {"name": "onboarding_ready", "arguments": {}})
                text = "Review Changes and select Complete."
            else:
                assert current == "Use make check"
                draft = {
                    "summary": "Add concise instructions and configure make check. Require tdd in Build.",
                    "edits": [
                        {"path": "AGENTS.md", "content": "# Project instructions\n\nRun make check.\n"},
                        {"path": ".agents/sakti.json", "content": json.dumps({"scripts": [{"name":"check","command":"make check","mode":"task","cwd":"."}]}) + "\n"},
                    ],
                    "workflow": [[], [], ["tdd"], []],
                }
                result = workflow_rpc("tools/call", {"name": draft_tool, "arguments": draft})["structuredContent"]
                assert result == {"pendingTurnCompletion": True, "requiresHumanApproval": True}
                text = "Confirm the proposed instructions and check command."
        elif "You are a Sakti subagent" in instructions:
            assert Path.cwd().name.startswith("subagent-")
            assert json.loads(p["prompt"][1]["text"].split(": ", 1)[1]) == []
            assert current == "Independent assessment\n\nCompare these tradeoffs.\n\nContext from parent:\nPrefer a small change."
            assert json.loads(instructions.split("Pinned Project evidence (JSON): ", 1)[1])["projects"] == []
            text = "The smaller change is easier to review."
        elif "You are an Explore subagent" in instructions:
            assert Path.cwd().name.startswith("subagent-") and not any(Path.cwd().iterdir())
            assert json.loads(p["prompt"][1]["text"].split(": ", 1)[1]) == []
            assert current == "Trace source\n\nsource\n\nContext from parent:\nFind the committed marker."
            meta = p["_meta"]["saktiTools"]
            auth = {"sessionId": session, "binding": meta["binding"]}
            listing = rpc(meta["list"], auth)
            assert {tool["name"] for tool in listing["tools"]} == {"find_explore_files", "read_explore_file"}
            project, = json.loads(instructions.split("Pinned Project evidence (JSON): ", 1)[1])["projects"]
            read = dict(auth, name="read_explore_file")
            rpc(meta["call"], dict(auth, name="create_mission", arguments={}), -32602)
            rpc(meta["call"], dict(read, arguments={"project_id": other, "path": "source.txt"}), -32602)
            files = rpc(meta["call"], dict(auth, name="find_explore_files",
                                           arguments={"project_id": project["project_id"], "query": "SOURCE"}))
            assert files["paths"] == ["source.txt"]
            reply = rpc(meta["call"], dict(read, arguments={"project_id": project["project_id"], "path": "source.txt"}))
            assert reply["text"] and reply["commit"] == project["commit"]
            (root / "reached-explore-child").touch()
            deadline = time.monotonic() + 12
            while (root / "hold-explore-child").exists():
                assert time.monotonic() < deadline
                time.sleep(0.02)
            text = "Found the committed source."
        elif role_case and Path.cwd().name == "plan-cwd":
            assert "saktiTools" in p["_meta"] and "Captain" in instructions
            meta = p["_meta"]["saktiTools"]
            listing = rpc(meta["list"], {"sessionId": session, "binding": meta["binding"]})
            assert listing["projects"] == []
            assert "complete_task" not in {tool["name"] for tool in listing["tools"]}
            if current == "first":
                assert history == [] and settings == {"model": "large", "thinking": "high"}
                descriptor, = [tool for tool in listing["tools"] if tool["name"] == "read_skill"]
                [metadata] = [json.loads(line) for line in descriptor["description"].splitlines() if line.startswith("{")]
                assert metadata["name"] == "plan-fixture"
                assert metadata["description"] == "Use for a plan fixture."
                assert set(metadata) == {"name", "description"}
                assert "name" in descriptor["inputSchema"]["properties"]
                assert "skill_id" not in descriptor["inputSchema"]["properties"]
                assert "# Example skill" not in descriptor["description"]
                scope = {"sessionId": session, "binding": meta["binding"], "name": "read_skill"}
                enabled, = rpc(meta["call"], dict(scope, arguments={}))["skills"]
                assert enabled == metadata
                data = rpc(meta["call"], dict(scope, arguments={"name": metadata["name"]}))
                assert data["name"] == "plan-fixture" and "skill_id" not in data
                assert data["content"].endswith("# Example skill\n")
            elif current == "custom-model":
                assert settings["model"] == "hosted/custom"
            else:
                assert current == "next" and settings == {"model": "small", "thinking": "low"}
                assert history == [{"user": "first", "assistant": "large:high"}]
                assert "read_skill" not in {tool["name"] for tool in listing["tools"]}
            text = settings["model"] + ":" + settings["thinking"]
        elif current == "recover-build":
            access = p["_meta"]["saktiTools"]
            scope = {"sessionId": session, "binding": access["binding"]}
            tool = "retry_build_preparation"
            assert {item["name"] for item in rpc(access["list"], scope)["tools"]} == {tool}
            assert "branch_taken" in instructions
            rpc(access["call"], dict(scope, name=tool, arguments={"build_id": "another"}), -32602)
            call = dict(scope, name=tool, arguments={})
            assert rpc(access["call"], call)["status"] == "queued"
            rpc(access["call"], call, -32602)
            text = "The Host queued the preparation retry."
        elif current in {"discussion", "spec-draft"} and "saktiTools" in p.get("_meta", {}):
            meta = p["_meta"]["saktiTools"]
            auth = {"sessionId": session, "binding": meta["binding"]}
            tools = rpc(meta["list"], auth)["tools"]
            assert "propose_specification" in {tool["name"] for tool in tools}
            if current == "spec-draft":
                result = rpc(meta["call"], dict(auth, name="propose_specification",
                             arguments={"markdown": "Structured draft.", "projects": []}))
                assert result == {"pendingTurnCompletion": True, "requiresHumanApproval": True}
            text = "Let's discuss the spec."
        elif "saktiTools" in p.get("_meta", {}):
            staged(p["_meta"]["saktiTools"], current)
            text = "Pending." if current.startswith("refs-") else "Review requested."
        else:
            rpc("_sakti/tools/list", {"sessionId": session}, -32601)
            text = "null"
            if current == "discussion":
                text = '{"markdown":"Chat must not save this as a draft.","projects":[]}'
            if current == "Implement an API change":
                text = "Which API response should change?"
        send(method="session/update", params={"sessionId": session, "update": {
            "sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}}})
        result = {"stopReason": "end_turn"}
    elif method == "session/cancel":
        break
    else:
        raise AssertionError(method)
    send(id=req["id"], result=result)
