"""Dependency-free contract check on Sakti's v3.2.1 LocalHarnessHost wrapper."""
import asyncio
from dataclasses import dataclass
import importlib.util
import os
from pathlib import Path
import sys
from types import ModuleType, SimpleNamespace as NS

path = Path(__file__).resolve().parents[2] / "src/harnesses/providers/vibe/workflow-site.py"
for name in ("vibe", "vibe.app_server", "vibe.app_server._client_provided_tools", "vibe.app_server.local"):
    sys.modules[name] = ModuleType(name)
sys.modules["vibe"].__version__ = "3.2.1"
cpt = sys.modules["vibe.app_server._client_provided_tools"]
for name in ("ClientToolDefinition", "ClientToolError", "ClientToolResult", "ClientTools"):
    setattr(cpt, name, NS)

@dataclass
class MockError:
    message: str
    details: object = None

cpt.ClientToolError = MockError

@dataclass
class Options:
    sid: str
    client_tools: object = None

class Host:
    async def start(self, options):
        opts = await self.connect(options)
        assert opts.client_tools.definitions[0].name == "sakti_codemode"
        self.tools = opts.client_tools
        return NS(session_id=opts.sid)

    async def connect(self, options):
        return options

sys.modules["vibe.app_server.local"].LocalHarnessHost = Host
os.environ["SAKTI_VIBE_CODEMODE_ONLY"] = "1"
os.environ["SAKTI_VIBE_CONTINUITY_SESSION"] = "prior"
os.environ.pop("SAKTI_VIBE_WORKFLOW_BRIDGE", None)
spec = importlib.util.spec_from_file_location("sakti_workflow_site", path)
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)

async def run():
    events = []
    async def request(self, method, params):
        events.append((method, params))
        return {"structuredContent": {"test": True}, "content":[{"type":"text","text":"ok"}]}
    mod.SaktiTools.request = request
    mod.install(Path("/unused"), [{"name":"sakti_codemode","description":"test","inputSchema":{}}])
    host = Host()
    await host.start(Options("identity-probe"))
    assert not events
    await host.start(Options("prior"))
    assert events == [("_sakti/ready", {"names":["sakti_codemode"]})]
    def call(sid):
        return NS(caller=NS(session_id=sid,root_session_id=sid,parent_session_id=None),
                  name="sakti.sakti_codemode",input={"code":"return 0"})
    denied = await host.tools.runner.call_tool(call("identity-probe"))
    assert hasattr(denied, "error") and len(events) == 1
    typo = call("prior")
    typo.name = "sakti.sakaki"
    denied = await host.tools.runner.call_tool(typo)
    assert "Call sakti.sakti_codemode" in denied.error.message and len(events) == 1
    result = await host.tools.runner.call_tool(call("prior"))
    assert result.output["output"] == "ok" and events[-1][0] == "tools/call"
    try:
        await host.start(Options("prior"))
    except ValueError:
        assert len(events) == 2
    else:
        raise AssertionError("duplicate session admitted")

asyncio.run(run())
