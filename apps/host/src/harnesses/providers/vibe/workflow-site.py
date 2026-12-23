"""Mount Sakti's turn-scoped tools in the pinned Vibe ACP local harness."""

import asyncio
from dataclasses import replace
import json
import os
from pathlib import Path

from vibe import __version__
from vibe.app_server._client_provided_tools import (
    ClientToolDefinition,
    ClientToolError,
    ClientToolResult,
    ClientTools,
)
from vibe.app_server.local import LocalHarnessHost

CODEMODE_ONLY = os.environ.pop("SAKTI_VIBE_CODEMODE_ONLY", "") == "1"
EXPECTED_SESSION = os.environ.pop("SAKTI_VIBE_CONTINUITY_SESSION", "") if CODEMODE_ONLY else ""
MAX_REPLY = 1024 * 1024


class SaktiTools:
    def __init__(self, socket):
        self.socket = socket
        self.session_id = None

    async def request(self, method, params):
        async with asyncio.timeout(630 if CODEMODE_ONLY and method == "tools/call" else 175):
            reader, writer = await asyncio.open_unix_connection(
                self.socket, limit=MAX_REPLY
            )
            try:
                async def send(**frame):
                    writer.write(json.dumps({"jsonrpc": "2.0", **frame}).encode() + b"\n")
                    await writer.drain()

                async def receive(id):
                    response = json.loads(await reader.readline())
                    if response.get("id") != id or "result" not in response:
                        raise ValueError("Sakti rejected the tool request")
                    return response["result"]

                await send(id=1, method="initialize", params={
                    "protocolVersion": "2025-06-18",
                    "capabilities": {},
                    "clientInfo": {"name": "sakti-vibe", "version": "1"},
                })
                await receive(1)
                await send(method="notifications/initialized")
                await send(id=2, method=method, params=params)
                return await receive(2)
            finally:
                writer.close()

    async def call_tool(self, call):
        scope = call.caller
        namespace, _, name = call.name.partition(".")
        if CODEMODE_ONLY and call.name != "sakti.sakti_codemode":
            return ClientToolResult(error=ClientToolError(
                "This tool is unavailable. Call sakti.sakti_codemode to use the tools available for this turn."
            ))
        if namespace != "sakti" or not name or not isinstance(call.input, dict) or (
            scope is None or scope.parent_session_id is not None
            or scope.session_id != scope.root_session_id
            or (EXPECTED_SESSION and str(scope.session_id) != self.session_id)
        ):
            return ClientToolResult(error=ClientToolError("Invalid Sakti tool call"))
        try:
            reply = await self.request("tools/call", {
                "name": name, "arguments": call.input,
            })
        except (OSError, TimeoutError, ValueError):
            return ClientToolResult(error=ClientToolError("Sakti rejected the tool request"))
        if reply.get("isError"):
            text = "\n".join(
                block.get("text", "")
                for block in (reply.get("content") or [])
                if isinstance(block, dict) and block.get("type") == "text"
            )
            return ClientToolResult(error=ClientToolError(
                text if CODEMODE_ONLY and text else "Sakti rejected the tool request",
                details=reply.get("structuredContent"),
            ))
        if CODEMODE_ONLY:
            text = "\n".join(
                block.get("text", "")
                for block in (reply.get("content") or [])
                if isinstance(block, dict) and block.get("type") == "text"
            )
            output = dict(reply.get("structuredContent") or {})
            output["output"] = text
            return ClientToolResult(output=output)
        return ClientToolResult(output=reply["structuredContent"])


def install(socket, catalog):
    if CODEMODE_ONLY and (
        not isinstance(catalog, list) or len(catalog) != 1
        or catalog[0].get("name") != "sakti_codemode"
    ):
        raise ValueError("An exact singleton Sakti Code Mode catalog is required")
    runner = SaktiTools(socket)
    tools = ClientTools(
        definitions=[
            ClientToolDefinition(
                namespace="sakti",
                name=tool["name"],
                description=tool["description"],
                input_schema=tool["inputSchema"],
                model_access="direct",
            )
            for tool in catalog
        ],
        runner=runner,
        timeout=630 if CODEMODE_ONLY else 175,
    )
    connect = LocalHarnessHost.connect
    start = LocalHarnessHost.start

    async def connect_with_sakti(self, options):
        # ACP opens a passive account connection before the working session.
        # Vibe requires both connections to use the same catalog object.
        if options.client_tools is not None:
            raise ValueError("Sakti requires an exclusive client tool catalog")
        return await connect(self, replace(options, client_tools=tools))

    async def start_with_sakti(self, options):
        session = await start(self, options)
        if EXPECTED_SESSION:
            # An identity-only session/new must not attest a later session/load.
            # v3.2.1 LocalHarnessHost.start returns the opened AppServerSession.
            actual = str(session.session_id)
            if EXPECTED_SESSION != "new" and actual != EXPECTED_SESSION:
                return session
            if runner.session_id is not None:
                raise ValueError("Duplicate Vibe continuity session")
            runner.session_id = actual
        await runner.request("_sakti/ready", {"names": [tool.name for tool in tools.definitions]})
        return session

    LocalHarnessHost.connect = connect_with_sakti
    LocalHarnessHost.start = start_with_sakti


if os.environ.pop("SAKTI_VIBE_WORKFLOW_BRIDGE", "") == "1" and __version__ == "3.2.1":
    directory = Path(__file__).parent
    install(directory / "mcp", json.loads((directory / "tools.json").read_text()))
