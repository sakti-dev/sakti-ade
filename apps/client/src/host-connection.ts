export const hostOrigin = "http://127.0.0.1:47735";
const healthUrl = `${hostOrigin}/v1/health`;
const protocolVersion = 1;
const probeTimeoutMs = 5_000;

export async function checkHost(signal: AbortSignal) {
  let body: string;
  try {
    const response = await fetch(healthUrl, {
      cache: "no-store",
      signal: AbortSignal.any([signal, AbortSignal.timeout(probeTimeoutMs)]),
    });
    if (response.status !== 200) {
      return "Host unavailable";
    }
    body = await response.text();
  } catch {
    return "Host unavailable";
  }

  let payload: unknown;
  try {
    payload = JSON.parse(body);
  } catch {
    return "Invalid Host response";
  }

  if (
    typeof payload !== "object" ||
    payload === null ||
    !("protocol_version" in payload) ||
    typeof payload.protocol_version !== "number" ||
    !Number.isInteger(payload.protocol_version) ||
    payload.protocol_version < 0 ||
    payload.protocol_version > 65_535 ||
    !("status" in payload) ||
    payload.status !== "ok"
  ) {
    return "Invalid Host response";
  }

  return payload.protocol_version === protocolVersion
    ? "Host connected"
    : "Incompatible Host version";
}
