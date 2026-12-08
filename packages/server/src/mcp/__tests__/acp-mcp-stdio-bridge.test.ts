import { once } from "node:events";
import { createServer } from "node:http";
import type {
  IncomingHttpHeaders,
  IncomingMessage,
  ServerResponse,
} from "node:http";
import { PassThrough } from "node:stream";
import { setTimeout as delay } from "node:timers/promises";

import { describe, expect, it } from "vite-plus/test";

import {
  JSON_RPC_PARSE_ERROR,
  MCP_BRIDGE_ENV,
  MCP_PROTOCOL_VERSION_HEADER,
  MCP_SESSION_ID_HEADER,
  resolveBridgeConfig,
  runStdioBridge,
  takeLines,
} from "../acp-mcp-stdio-bridge.ts";

const TOKEN = "test-token";
const WORKSPACE_ID = "ws-plan-1";
const SESSION_ID = "session-abc";
const PROTOCOL_VERSION = "2025-06-18";

const INITIALIZE_LINE = JSON.stringify({
  id: 1,
  jsonrpc: "2.0",
  method: "initialize",
  params: {
    capabilities: { tools: {} },
    clientInfo: { name: "acp-harness", version: "1.0.0" },
    protocolVersion: PROTOCOL_VERSION,
  },
});

const TOOLS_LIST_LINE = JSON.stringify({
  id: 2,
  jsonrpc: "2.0",
  method: "tools/list",
  params: { _meta: { progressToken: "list-1" }, unknownFutureField: true },
});

/** Carries raw `U+2028` / `U+2029`, which must never frame a line early. */
const TOOLS_CALL_LINE = JSON.stringify({
  id: 3,
  jsonrpc: "2.0",
  method: "tools/call",
  params: {
    arguments: { name: "Mission\u2028Alpha", note: "paragraph\u2029separator" },
    name: "create_mission",
  },
});

interface RecordedRequest {
  /** Arrival time at the mock endpoint, in epoch milliseconds. */
  readonly at: number;
  readonly body: string;
  readonly headers: IncomingHttpHeaders;
}

interface MockMcpServer {
  readonly initializeRespondedAt: () => number | undefined;
  readonly requests: readonly RecordedRequest[];
  readonly url: string;
  readonly close: () => Promise<void>;
}

interface BridgeRun {
  readonly initializeRespondedAt: number | undefined;
  readonly outputLines: readonly string[];
  readonly requests: readonly RecordedRequest[];
}

const asRecord = (value: unknown): Record<string, unknown> =>
  typeof value === "object" && value !== null
    ? (value as Record<string, unknown>)
    : {};

const parseJson = (text: string): unknown => {
  try {
    return JSON.parse(text);
  } catch {
    return undefined;
  }
};

const jsonRpcOf = (body: string): Record<string, unknown> =>
  asRecord(parseJson(body));

const headerValue = (
  headers: IncomingHttpHeaders,
  name: string
): string | undefined => {
  const value = headers[name];
  return typeof value === "string" ? value : undefined;
};

const readBody = async (request: IncomingMessage): Promise<string> => {
  const chunks: Buffer[] = [];
  for await (const chunk of request as AsyncIterable<Buffer>) {
    chunks.push(chunk);
  }
  return Buffer.concat(chunks).toString("utf-8");
};

/**
 * Minimal Streamable HTTP `/mcp`: captures session headers on `initialize`,
 * answers `202` to notifications, and echoes any other body so the test can
 * prove byte-identical round-tripping.
 */
const startMockMcpServer = async (
  options: { readonly initializeDelayMs?: number } = {}
): Promise<MockMcpServer> => {
  const requests: RecordedRequest[] = [];
  const initializeDelayMs = options.initializeDelayMs ?? 0;
  let initializeRespondedAt: number | undefined;

  const respond = async (
    request: IncomingMessage,
    response: ServerResponse
  ): Promise<void> => {
    const body = await readBody(request);
    requests.push({ at: Date.now(), body, headers: { ...request.headers } });
    const message = jsonRpcOf(body);
    if (message["method"] === "initialize") {
      await delay(initializeDelayMs);
      const reply = JSON.stringify({
        id: message["id"] ?? null,
        jsonrpc: "2.0",
        result: {
          capabilities: { tools: { listChanged: true } },
          protocolVersion: PROTOCOL_VERSION,
          serverInfo: { name: "sakti-mock", version: "0.0.0" },
        },
      });
      response.writeHead(200, {
        "content-type": "application/json",
        [MCP_PROTOCOL_VERSION_HEADER]: PROTOCOL_VERSION,
        [MCP_SESSION_ID_HEADER]: SESSION_ID,
      });
      response.end(reply);
      initializeRespondedAt = Date.now();
      return;
    }
    if (message["id"] === undefined) {
      response.writeHead(202);
      response.end();
      return;
    }
    response.writeHead(200, { "content-type": "application/json" });
    response.end(body);
  };

  const server = createServer((request, response) => {
    void respond(request, response);
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  const address = server.address();
  if (address === null || typeof address === "string") {
    throw new Error("mock MCP server did not bind a TCP port");
  }
  return {
    close: async () => {
      server.closeAllConnections();
      server.close();
      await once(server, "close");
    },
    initializeRespondedAt: () => initializeRespondedAt,
    requests,
    url: `http://127.0.0.1:${address.port}/mcp`,
  };
};

/** Drains everything the bridge wrote, using the bridge's own framer. */
const readOutput = (stream: PassThrough): readonly string[] => {
  let text = "";
  let chunk = stream.read() as string | null;
  while (chunk !== null) {
    text += chunk;
    chunk = stream.read() as string | null;
  }
  return takeLines(text).lines;
};

const runBridge = async (
  lines: readonly string[],
  options: { readonly initializeDelayMs?: number } = {}
): Promise<BridgeRun> => {
  const server = await startMockMcpServer(options);
  const stdin = new PassThrough();
  const stdout = new PassThrough();
  stdout.setEncoding("utf-8");
  try {
    const running = runStdioBridge({
      env: {
        [MCP_BRIDGE_ENV.endpoint]: server.url,
        [MCP_BRIDGE_ENV.token]: TOKEN,
        [MCP_BRIDGE_ENV.toolExposure]: "deferred",
        [MCP_BRIDGE_ENV.workspaceId]: WORKSPACE_ID,
      },
      stdin,
      stdout,
    });
    for (const line of lines) {
      stdin.write(`${line}\n`);
    }
    stdin.end();
    await running;
    return {
      initializeRespondedAt: server.initializeRespondedAt(),
      outputLines: readOutput(stdout),
      requests: server.requests,
    };
  } finally {
    await server.close();
  }
};

describe("runStdioBridge", () => {
  it("relays initialize, tools/list and tools/call verbatim with session headers", async () => {
    const run = await runBridge([
      INITIALIZE_LINE,
      TOOLS_LIST_LINE,
      TOOLS_CALL_LINE,
    ]);

    expect(
      run.requests.map((request) => jsonRpcOf(request.body)["method"])
    ).toEqual(["initialize", "tools/list", "tools/call"]);
    const [initializeRequest, toolsListRequest, toolsCallRequest] =
      run.requests;
    expect(toolsListRequest.body).toBe(TOOLS_LIST_LINE);
    expect(toolsCallRequest.body).toBe(TOOLS_CALL_LINE);

    // `U+2028` / `U+2029` survive as one line each, so the echoed body is
    // byte-identical to what the harness sent.
    expect(run.outputLines).toHaveLength(3);
    const [initializeReply, toolsListEcho, toolsCallEcho] = run.outputLines;
    expect(
      asRecord(asRecord(parseJson(initializeReply)).result)["protocolVersion"]
    ).toBe(PROTOCOL_VERSION);
    expect(toolsListEcho).toBe(TOOLS_LIST_LINE);
    expect(toolsCallEcho).toBe(TOOLS_CALL_LINE);

    for (const request of run.requests) {
      expect(headerValue(request.headers, "x-sakti-token")).toBe(TOKEN);
      expect(headerValue(request.headers, "x-sakti-workspace-id")).toBe(
        WORKSPACE_ID
      );
      expect(headerValue(request.headers, "x-sakti-tool-exposure")).toBe(
        "deferred"
      );
    }
    expect(
      headerValue(initializeRequest.headers, MCP_SESSION_ID_HEADER)
    ).toBeUndefined();
    expect(
      headerValue(initializeRequest.headers, MCP_PROTOCOL_VERSION_HEADER)
    ).toBeUndefined();
    for (const request of [toolsListRequest, toolsCallRequest]) {
      expect(headerValue(request.headers, MCP_SESSION_ID_HEADER)).toBe(
        SESSION_ID
      );
      expect(headerValue(request.headers, MCP_PROTOCOL_VERSION_HEADER)).toBe(
        PROTOCOL_VERSION
      );
    }
  });

  it("holds later lines behind the session barrier until initialize settles", async () => {
    const run = await runBridge([INITIALIZE_LINE, TOOLS_LIST_LINE], {
      initializeDelayMs: 60,
    });

    expect(
      run.requests.map((request) => jsonRpcOf(request.body)["method"])
    ).toEqual(["initialize", "tools/list"]);
    const initializedAt = run.initializeRespondedAt ?? 0;
    expect(initializedAt).toBeGreaterThan(0);
    const [, toolsListRequest] = run.requests;
    expect(toolsListRequest.at).toBeGreaterThanOrEqual(initializedAt);
  });

  it("accepts notifications silently and reports unparseable lines locally", async () => {
    const notificationLine = JSON.stringify({
      jsonrpc: "2.0",
      method: "notifications/initialized",
    });
    const malformedLine = '{"id":9,"jsonrpc":"2.0","method":"tools/list"';
    const run = await runBridge([
      INITIALIZE_LINE,
      notificationLine,
      malformedLine,
    ]);

    // The notification is forwarded (202, empty) and the malformed line never
    // reaches the endpoint.
    expect(
      run.requests.map((request) => jsonRpcOf(request.body)["method"])
    ).toEqual(["initialize", "notifications/initialized"]);
    expect(run.outputLines).toHaveLength(2);
    const parseErrorReply = asRecord(parseJson(run.outputLines[1]));
    expect(asRecord(parseErrorReply["error"])["code"]).toBe(
      JSON_RPC_PARSE_ERROR
    );
    expect(parseErrorReply["id"]).toBeNull();
  });
});

describe("takeLines", () => {
  it("splits only on newline so U+2028 and U+2029 never frame early", () => {
    const payload = `{"a":"x\u2028y\u2029z"}`;
    const framed = takeLines(`${payload}\npartial`);

    expect(framed.lines).toEqual([payload]);
    expect(framed.rest).toBe("partial");
  });

  it("drops the carriage return of a CRLF stream", () => {
    expect(takeLines('{"id":1}\r\n').lines).toEqual(['{"id":1}']);
  });
});

describe("resolveBridgeConfig", () => {
  it("reads the SAKTI_MCP_* environment", () => {
    const config = resolveBridgeConfig({
      env: {
        [MCP_BRIDGE_ENV.endpoint]: "http://127.0.0.1:9/mcp",
        [MCP_BRIDGE_ENV.token]: "token",
        [MCP_BRIDGE_ENV.toolExposure]: "deferred-proxy",
        [MCP_BRIDGE_ENV.workspaceId]: "ws-1",
      },
    });

    expect(config).toEqual({
      endpoint: "http://127.0.0.1:9/mcp",
      token: "token",
      toolExposure: "deferred-proxy",
      workspaceId: "ws-1",
    });
  });

  it("fails when the endpoint is missing", () => {
    expect(() => resolveBridgeConfig({ env: {} })).toThrow(
      /SAKTI_MCP_ENDPOINT/u
    );
  });
});
