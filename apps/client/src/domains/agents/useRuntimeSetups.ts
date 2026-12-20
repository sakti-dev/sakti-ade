import { cleanup, signal } from "nsh";
import {
  InstallationError,
  installAgent,
  probeAgent,
  readInstallation,
  type AgentInstallation,
  type AgentProbe,
  type InstallAgentRequest,
} from "./installation-api";

// Preserve an unconfirmed ID across navigation in this Client, not in a saved profile or selection.
// After process restart, GET recovers any accepted operation. Mounting never submits one.
const receipts = new Map<string, InstallAgentRequest>();
type Options = {
  disabled: () => boolean;
  embedded: () => boolean;
  isEnabled: (id: string) => boolean;
  onProbe: (result: AgentProbe) => void;
  onEnablement: (id: string) => void | Promise<void>;
};

function createRuntimeSetup(id: string, options: Options) {
  const state = signal<AgentInstallation | null>(null),
    probe = signal<AgentProbe | null>(null);
  const notice = signal(""),
    working = signal<"read" | "poll" | "install" | "probe" | null>(null);
  const enabling = signal(false);
  const ambiguous = signal(id !== "pi" && receipts.has(id)),
    stale = signal(false);
  const life = new AbortController();
  let timer: ReturnType<typeof setTimeout> | undefined;
  let enableAfterInstall = false;
  function stopTimer() {
    if (timer !== undefined) clearTimeout(timer);
    timer = undefined;
  }
  function stop() {
    stopTimer();
    life.abort();
  }
  const foreground = () => (working() === "poll" ? null : working());
  const locked = () => options.disabled() || foreground() !== null;
  function display(i: AgentInstallation) {
    const previous = state();
    if (
      !previous ||
      previous.state !== i.state ||
      previous.request_id !== i.request_id ||
      previous.requested_version !== i.requested_version ||
      previous.active_version !== i.active_version ||
      previous.error_code !== i.error_code
    )
      state.set(i);
    stale.set(false);
    notice.set("");
    const receipt = receipts.get(i.agent_id);
    if (
      receipt &&
      i.request_id === receipt.request_id &&
      i.requested_version === receipt.expected_version
    ) {
      receipts.delete(i.agent_id);
    }
    ambiguous.set(receipts.has(i.agent_id));
    stopTimer();
    if (i.state === "installing")
      timer = setTimeout(() => {
        timer = undefined;
        void refresh(true);
      }, 800);
    else if (enableAfterInstall && !ambiguous()) {
      enableAfterInstall = false;
      if (i.state === "installed") {
        const scope = life.signal;
        queueMicrotask(() => {
          if (!scope.aborted) void check(true);
        });
      } else enabling.set(false);
    }
  }
  async function refresh(background = false) {
    const scope = life.signal;
    if (working() || scope.aborted) return;
    stopTimer();
    working.set(background ? "poll" : "read");
    try {
      const next = await readInstallation(id, scope);
      if (!scope.aborted) display(next);
    } catch (err) {
      if (!scope.aborted) {
        enabling.set(false);
        enableAfterInstall = false;
        stale.set(true);
        notice.set(
          err instanceof InstallationError
            ? err.message
            : "Could not read installation status. Refresh to check again.",
        );
      }
    } finally {
      if (!scope.aborted) working.set(null);
    }
  }
  function mayInstall() {
    const i = state();
    return (
      !!i &&
      !stale() &&
      i.state !== "installing" &&
      (ambiguous() ||
        (i.state !== "unsupported_platform" &&
          (i.active_version !== i.requested_version || i.state === "failed")))
    );
  }
  async function install(turnOn = false) {
    const i = state(),
      scope = life.signal;
    if (!i || locked() || scope.aborted || !mayInstall()) return;
    enableAfterInstall = turnOn;
    const request = receipts.get(id) ?? {
      request_id: crypto.randomUUID(),
      expected_version: i.requested_version,
    };
    receipts.set(id, request);
    working.set("install");
    stopTimer();
    notice.set("");
    probe.set(null);
    try {
      const next = await installAgent(id, request, scope);
      if (!scope.aborted) display(next);
    } catch (err) {
      if (scope.aborted) return;
      enabling.set(false);
      enableAfterInstall = false;
      if (err instanceof InstallationError && err.code !== "store_unavailable") {
        receipts.delete(id);
        ambiguous.set(false);
        stale.set(true);
        notice.set(err.message);
      } else {
        ambiguous.set(true);
        notice.set(
          options.embedded()
            ? "Installation was not confirmed. Refresh status or use the switch to retry."
            : "Installation was not confirmed. Refresh status or retry the same request.",
        );
      }
    } finally {
      if (!scope.aborted) working.set(null);
    }
  }
  async function check(turnOn = false) {
    const scope = life.signal;
    if (locked() || ambiguous() || state()?.state === "installing" || scope.aborted) return;
    stopTimer();
    working.set("probe");
    notice.set("");
    probe.set(null);
    let installMissing = false;
    try {
      const result = await probeAgent(id, scope);
      if (!scope.aborted) {
        installMissing =
          turnOn &&
          (result.status === "unavailable" ||
            (id === "mistral-vibe" && result.status === "incompatible")) &&
          state()?.active_version == null &&
          mayInstall();
        if (!installMissing) {
          probe.set(result);
          options.onProbe(result);
          if (turnOn && result.status === "ready" && !options.isEnabled(id))
            await options.onEnablement(id);
        }
      }
    } catch (err) {
      if (!scope.aborted)
        notice.set(
          err instanceof InstallationError
            ? err.message
            : "Could not check this runtime. Try again.",
        );
    } finally {
      if (!scope.aborted) {
        working.set(null);
        if (turnOn && !installMissing) enabling.set(false);
      }
    }
    if (installMissing && !scope.aborted) await install(true);
  }
  function turnOn() {
    if (locked() || enabling() || state()?.state === "installing" || (ambiguous() && !mayInstall()))
      return;
    enabling.set(true);
    if (ambiguous()) {
      void install(true);
    } else {
      void check(true);
    }
  }
  return {
    state,
    probe,
    notice,
    foreground,
    enabling,
    ambiguous,
    mayInstall,
    refresh,
    install,
    check,
    turnOn,
    stop,
  };
}

export function useRuntimeSetups(options: Options) {
  const setups = signal(new Map<string, ReturnType<typeof createRuntimeSetup>>());
  cleanup(() => {
    for (const setup of setups().values()) setup.stop();
  });

  function open(id: string) {
    if (setups().has(id)) return;
    const setup = createRuntimeSetup(id, options);
    setups.update((current) => new Map(current).set(id, setup));
    if (id !== "pi") void setup.refresh();
  }

  return {
    get: (id: string) => setups().get(id),
    enabling: () => Array.from(setups().values()).some((setup) => setup.enabling()),
    open,
  };
}
