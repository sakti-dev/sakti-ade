// Read-only orchestration preview: the plan set a Leader submitted for one
// specification revision. Approval happens through Build (see ../build/api).
import { hostOrigin } from "~/shared/host/host-connection";
import { bytes, uuid } from "../wire";
import { SpecifyError } from "../specify/api";
import { isSubmission, type OrchestrationSubmission } from "./wire";

const limit = 256 * 1024;
const invalid = () => new Error("Invalid orchestration response");

/** No plan submitted is a normal state, including on a Host without the route. */
export async function submission(
  id: string,
  signal: AbortSignal,
): Promise<OrchestrationSubmission | null> {
  if (!uuid(id)) throw new SpecifyError("invalid_request");
  const response = await fetch(hostOrigin + "/v1/missions/" + id + "/orchestration/submission", {
    cache: "no-store",
    redirect: "error",
    signal: AbortSignal.any([signal, AbortSignal.timeout(8000)]),
  });
  if (response.status === 404) return null;
  const raw = await response.text();
  if (raw.length > limit || bytes(raw) > limit) throw invalid();
  let value: unknown;
  try {
    value = JSON.parse(raw);
  } catch {
    throw invalid();
  }
  if (response.status !== 200) throw invalid();
  if (value === null) return null;
  if (!isSubmission(value)) throw invalid();
  return value;
}
