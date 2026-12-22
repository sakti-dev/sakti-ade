import { effect, signal, untracked } from "nsh";
import type { AgentSelection } from "~/contracts/agent-selection";
import { useModelPicker } from "~/domains/agents/useModelPicker";
import { sameSelection } from "~/domains/mission/wire";
import type { useWorkerConversation } from "./useWorkerConversation";

const workerOptions: Record<string, { key: string; fallback: string }> = {
  codex: { key: "reasoning_effort", fallback: "medium" },
  pi: { key: "thought_level", fallback: "low" },
  "mistral-vibe": { key: "thinking", fallback: "low" },
};

export function useWorkerModel(
  chat: ReturnType<typeof useWorkerConversation>,
  visible: () => boolean,
) {
  const picker = useModelPicker(
    undefined,
    (agent) => !!workerOptions[agent.agent_id] && agent.models.length > 0,
  );
  const confirming = signal(false);
  const current = () => chat.data()?.selection;
  const candidate = (): AgentSelection | undefined => {
    const picked = picker.selection();
    const active = current();
    if (!picked || !active || !picked.configuration.model) return undefined;
    const config = picked.configuration;
    const choice = workerOptions[config.agent_id];
    if (!choice) return undefined;
    const descriptor = picker.agents().find(({ agent_id }) => agent_id === config.agent_id);
    const option = descriptor?.options.find(
      ({ option_id }) =>
        option_id === choice.key || (config.agent_id === "pi" && option_id === "thinking_level"),
    );
    const previous =
      active.configuration.agent_id === config.agent_id
        ? active.configuration.options[choice.key]
        : undefined;
    const value =
      config.options[choice.key] ??
      (option && config.options[option.option_id]) ??
      (previous && option?.values.includes(previous) ? previous : undefined) ??
      (option?.values.includes(choice.fallback) ? choice.fallback : option?.values[0]);
    if (!value) return undefined;
    return { profile_id: null, configuration: { ...config, options: { [choice.key]: value } } };
  };
  const next = () => {
    const active = current();
    const picked = candidate();
    return active && picked && !sameSelection({ ...active, profile_id: null }, picked)
      ? picked
      : undefined;
  };
  const pending = () =>
    next() ??
    chat
      .data()
      ?.messages.find(
        ({ status, selection }) =>
          !!selection &&
          (status === "queued" || status === "dispatching") &&
          !sameSelection(current() ?? null, selection),
      )?.selection;
  const handoff = () =>
    !!next() && next()?.configuration.agent_id !== current()?.configuration.agent_id;
  const canSend = () => chat.canSend() && (!picker.selection() || !!candidate());
  effect(() => {
    if (!visible()) untracked(() => picker.setOpen(false));
  });
  function send(confirmed = false, dismissApprovals?: readonly string[]) {
    if (!canSend()) return;
    if (handoff() && !confirmed) {
      confirming.set(true);
      return;
    }
    const selection = next();
    confirming.set(false);
    void chat.send(selection, dismissApprovals)?.then(() => {
      if (!chat.notice() && selection && sameSelection(selection, candidate() ?? null))
        picker.selection.set(null);
    });
  }
  return { picker, confirming, current, pending, canSend, send };
}
