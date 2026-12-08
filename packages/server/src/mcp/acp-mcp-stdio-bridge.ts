import type { Readable, Writable } from "node:stream";
import { pathToFileURL } from "node:url";

/**
 * `AcpMcpStdioBridge`: newline-delimited JSON-RPC on stdio, relayed to the
 * Sakti Streamable HTTP `/mcp` endpoint.
 *
 * ACP harnesses that cannot register HTTP MCP servers spawn this module as
 * their `sakti` stdio server instead, so they still get the same tools without
 * the tool surface being reimplemented here.
 *
 * Hardening rules (ported from T3 Code's `AcpMcpStdioBridge`):
 * - **Verbatim relay.** A line is forwarded byte-for-byte; its payload is
 *   parsed only to peek at `method`/`id`, never re-encoded or schema-decoded,
 *   so unknown fields survive the round trip.
 * - **`sessionBarrier`.** Lines are serialized until `initialize` settles and
 *   `mcp-session-id` / `mcp-protocol-version` are captured; every later
 *   request carries those headers.
 * - **Safe framing.** Only `\n` ends a line, so a payload containing raw
 *   `U+2028` / `U+2029` is never split mid-JSON.
 */

export const MCP_BRIDGE_ENV = {
  endpoint: "SAKTI_MCP_ENDPOINT",
  token: "SAKTI_MCP_TOKEN",
  toolExposure: "SAKTI_MCP_TOOL_EXPOSURE",
  workspaceId: "SAKTI_MCP_WORKSPACE_ID",
} as const;

export const MCP_SESSION_ID_HEADER = "mcp-session-id";
export const MCP_PROTOCOL_VERSION_HEADER = "mcp-protocol-version";

export const JSON_RPC_PARSE_ERROR = -32_700;
export const JSON_RPC_INTERNAL_ERROR = -32_603;

export type BridgeEnv = Readonly<Record<string, string | undefined>>;

export type JsonRpcId = string | number | null;

export interface StdioBridgeConfig {
  readonly endpoint: string;
  readonly token: string;
  readonly workspaceId: string;
  readonly toolExposure?: string;
}

export interface StdioBridgeOptions {
  readonly endpoint?: string;
  readonly token?: string;
  readonly workspaceId?: string;
  readonly toolExposure?: string;
  readonly env?: BridgeEnv;
  readonly stdin?: Readable;
  readonly stdout?: Writable;
  readonly fetch?: typeof globalThis.fetch;
}

interface JsonRpcPeek {
  readonly id?: JsonRpcId;
  readonly method?: string;
}

interface BridgeSessionState {
  initialized: boolean;
  sessionId?: string;
  protocolVersion?: string;
  /** Chain of in-order relays; only used until the session barrier opens. */
  gate: Promise<void>;
}

interface RelayContext {
  readonly config: StdioBridgeConfig;
  readonly fetch: typeof globalThis.fetch;
  readonly state: BridgeSessionState;
  readonly write: (payload: string) => void;
}

const ENV_HINT = "SAKTI_MCP_* environment variables";

const requiredValue = (value: string | undefined, key: string): string => {
  const trimmed = value?.trim() ?? "";
  if (trimmed.length === 0) {
    throw new Error(`${key} is required for the Sakti MCP stdio bridge`);
  }
  return trimmed;
};

/**
 * Resolves the `/mcp` endpoint, token, workspace, and optional exposure mode
 * from explicit options, falling back to the `SAKTI_MCP_*` environment.
 */
export const resolveBridgeConfig = (
  options: StdioBridgeOptions = {}
): StdioBridgeConfig => {
  const env = options.env ?? process.env;
  const toolExposure = (
    options.toolExposure ?? env[MCP_BRIDGE_ENV.toolExposure]
  )?.trim();
  return {
    endpoint: requiredValue(
      options.endpoint ?? env[MCP_BRIDGE_ENV.endpoint],
      MCP_BRIDGE_ENV.endpoint
    ),
    token: requiredValue(
      options.token ?? env[MCP_BRIDGE_ENV.token],
      MCP_BRIDGE_ENV.token
    ),
    workspaceId: requiredValue(
      options.workspaceId ?? env[MCP_BRIDGE_ENV.workspaceId],
      MCP_BRIDGE_ENV.workspaceId
    ),
    ...(toolExposure === undefined || toolExposure.length === 0
      ? {}
      : { toolExposure }),
  };
};

/**
 * Splits accumulated input into complete lines. `\n` is the only terminator
 * (a trailing `\r` from a CRLF stream is dropped), so raw `U+2028` / `U+2029`
 * inside a JSON string can never frame a line early.
 */
export const takeLines = (
  buffer: string
): { readonly lines: readonly string[]; readonly rest: string } => {
  const lines: string[] = [];
  let rest = buffer;
  let index = rest.indexOf("\n");
  while (index !== -1) {
    const line = rest.slice(0, index);
    lines.push(line.endsWith("\r") ? line.slice(0, -1) : line);
    rest = rest.slice(index + 1);
    index = rest.indexOf("\n");
  }
  return { lines, rest };
};

const asRecord = (value: unknown): Record<string, unknown> =>
  typeof value === "object" && value !== null
    ? (value as Record<string, unknown>)
    : {};

const toId = (value: unknown): JsonRpcId | undefined => {
  if (
    typeof value === "string" ||
    typeof value === "number" ||
    value === null
  ) {
    return value;
  }
  return undefined;
};

/** Peek-only parse: the original line is what gets relayed. */
const peekMessage = (line: string): JsonRpcPeek | null => {
  try {
    const parsed: unknown = JSON.parse(line);
    const record = asRecord(parsed);
    if (Object.keys(record).length === 0) {
      return null;
    }
    const { method } = record;
    const id = toId(record["id"]);
    return {
      ...(typeof method === "string" ? { method } : {}),
      ...(id === undefined ? {} : { id }),
    };
  } catch {
    return null;
  }
};

const errorLine = (id: JsonRpcId, code: number, message: string): string =>
  JSON.stringify({ error: { code, message }, id, jsonrpc: "2.0" });

const describeError = (error: unknown): string =>
  error instanceof Error ? error.message : String(error);

const captureSession = (state: BridgeSessionState, headers: Headers): void => {
  const sessionId = headers.get(MCP_SESSION_ID_HEADER)?.trim();
  if (sessionId !== undefined && sessionId.length > 0) {
    state.sessionId = sessionId;
  }
  const protocolVersion = headers.get(MCP_PROTOCOL_VERSION_HEADER)?.trim();
  if (protocolVersion !== undefined && protocolVersion.length > 0) {
    state.protocolVersion = protocolVersion;
  }
};

const requestHeaders = (
  config: StdioBridgeConfig,
  state: BridgeSessionState
): Record<string, string> => ({
  accept: "application/json, text/event-stream",
  "content-type": "application/json",
  "x-sakti-token": config.token,
  "x-sakti-workspace-id": config.workspaceId,
  ...(config.toolExposure === undefined
    ? {}
    : { "x-sakti-tool-exposure": config.toolExposure }),
  ...(state.sessionId === undefined
    ? {}
    : { [MCP_SESSION_ID_HEADER]: state.sessionId }),
  ...(state.protocolVersion === undefined
    ? {}
    : { [MCP_PROTOCOL_VERSION_HEADER]: state.protocolVersion }),
});

/**
 * Response bodies are JSON, but a Streamable HTTP server may answer with an
 * SSE event stream instead, so both framing modes are unwrapped into the raw
 * payloads written back to the harness.
 */
const extractPayloads = (
  contentType: string,
  body: string
): readonly string[] => {
  const lines = takeLines(`${body}\n`)
    .lines.map((line) => line.trim())
    .filter((line) => line.length > 0);
  if (!contentType.includes("text/event-stream")) {
    return lines;
  }
  const payloads: string[] = [];
  for (const line of lines) {
    if (!line.startsWith("data:")) {
      continue;
    }
    const payload = line.slice("data:".length).trim();
    if (payload.length === 0 || payload === "[DONE]") {
      continue;
    }
    payloads.push(payload);
  }
  return payloads;
};

const readPayloads = async (response: Response): Promise<readonly string[]> => {
  if (response.status === 202 || response.status === 204) {
    return [];
  }
  const body = await response.text();
  if (body.trim().length === 0) {
    return [];
  }
  return extractPayloads(response.headers.get("content-type") ?? "", body);
};

/**
 * One `write` per payload keeps stdout frames whole: a response body never
 * interleaves with another, even when relays overlap.
 */
const createLineWriter =
  (output: Writable): ((payload: string) => void) =>
  (payload) => {
    output.write(`${payload}\n`);
  };

/** A closed `stdout` means the harness is gone, which ends the relay quietly. */
const guardOutput = (output: Writable): void => {
  output.on("error", () => {
    // Nobody is listening any more; there is nothing to report to.
  });
};

const ignoreFailure = async (promise: Promise<void>): Promise<void> => {
  try {
    await promise;
  } catch {
    // Each relay reports its own failure on the wire; keep the queue moving.
  }
};

const relayLine = async (
  context: RelayContext,
  line: string
): Promise<void> => {
  const peek = peekMessage(line);
  if (peek === null) {
    context.write(errorLine(null, JSON_RPC_PARSE_ERROR, "parse error"));
    return;
  }
  const isInitialize = peek.method === "initialize";
  try {
    const response = await context.fetch(context.config.endpoint, {
      body: line,
      headers: requestHeaders(context.config, context.state),
      method: "POST",
    });
    captureSession(context.state, response.headers);
    for (const payload of await readPayloads(response)) {
      context.write(payload);
    }
  } catch (error) {
    if (peek.id !== undefined) {
      context.write(
        errorLine(peek.id, JSON_RPC_INTERNAL_ERROR, describeError(error))
      );
    }
  } finally {
    // The barrier opens even when `initialize` fails: later lines must learn
    // their own outcome instead of hanging behind it.
    if (isInitialize) {
      context.state.initialized = true;
    }
  }
};

const forEachLine = async (
  input: Readable,
  onLine: (line: string) => void
): Promise<void> => {
  input.setEncoding("utf-8");
  let buffer = "";
  for await (const chunk of input as AsyncIterable<string>) {
    buffer += chunk;
    const framed = takeLines(buffer);
    buffer = framed.rest;
    for (const line of framed.lines) {
      onLine(line);
    }
  }
  if (buffer.trim().length > 0) {
    onLine(buffer);
  }
};

/**
 * Relays stdin to `/mcp` until stdin closes, then drains in-flight requests.
 * Streams, `fetch`, and env are injectable so the relay can be driven without
 * a child process.
 */
export const runStdioBridge = async (
  options: StdioBridgeOptions = {}
): Promise<void> => {
  const config = resolveBridgeConfig(options);
  const output = options.stdout ?? process.stdout;
  guardOutput(output);
  const state: BridgeSessionState = {
    gate: Promise.resolve(),
    initialized: false,
  };
  const context: RelayContext = {
    config,
    fetch: options.fetch ?? globalThis.fetch,
    state,
    write: createLineWriter(output),
  };
  const inFlight: Promise<void>[] = [];

  const relay = (line: string): void => {
    if (line.trim().length === 0) {
      return;
    }
    if (state.initialized) {
      inFlight.push(ignoreFailure(relayLine(context, line)));
      return;
    }
    state.gate = state.gate.then(() => ignoreFailure(relayLine(context, line)));
  };

  await forEachLine(options.stdin ?? process.stdin, relay);
  await state.gate;
  await Promise.allSettled(inFlight);
};

/** Process entrypoint used when a harness spawns this module as its server. */
export const main = async (): Promise<void> => {
  try {
    await runStdioBridge();
  } catch (error) {
    process.stderr.write(
      `sakti mcp stdio bridge: ${describeError(error)} (${ENV_HINT})\n`
    );
    process.exitCode = 1;
  }
};

const isExecutedDirectly = (): boolean => {
  const [, entry] = process.argv;
  return entry !== undefined && import.meta.url === pathToFileURL(entry).href;
};

if (isExecutedDirectly()) {
  await main();
}
