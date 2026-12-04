import { createSignal, flush } from "solid-js";

export interface StateConfig<
  TState extends string,
  TValue,
  TEvent extends { type: string },
> {
  value?: TValue;
  on?: {
    [K in TEvent["type"]]?: (
      event: Extract<TEvent, { type: K }>,
      current: { state: TState; value: TValue }
    ) => TState | { state: TState; value: TValue } | undefined;
  };
}

export interface MachineConfig<
  TState extends string,
  TValue,
  TEvent extends { type: string },
> {
  initial: TState;
  initialValue: TValue;
  states: Record<TState, StateConfig<TState, TValue, TEvent>>;
}

export interface Machine<
  TState extends string,
  TValue,
  TEvent extends { type: string },
> {
  state: () => TState;
  value: () => TValue;
  send: (event: TEvent) => void;
  reset: () => void;
}

/**
 * Create a lightweight, SolidJS v2-native finite state machine.
 */
export const createMachine = <
  TState extends string,
  TValue,
  TEvent extends { type: string },
>(
  config: MachineConfig<TState, TValue, TEvent>
): Machine<TState, TValue, TEvent> => {
  const [state, setState] = createSignal<TState>(() => config.initial);
  const [value, setValue] = createSignal<TValue>(() => config.initialValue);

  const send = (event: TEvent) => {
    const currentState = state();
    const currentValue = value();
    const stateDef = config.states[currentState];
    const handler = stateDef.on?.[event.type as TEvent["type"]];

    if (!handler) {
      return;
    }

    const next = handler(event as Extract<TEvent, { type: TEvent["type"] }>, {
      state: currentState,
      value: currentValue,
    });

    if (next === undefined) {
      return;
    }

    if (typeof next === "string") {
      setState(() => next);
    } else {
      setState(() => next.state);
      setValue(() => next.value);
    }
    flush();
  };

  const reset = () => {
    setState(() => config.initial);
    setValue(() => config.initialValue);
    flush();
  };

  return { state, value, send, reset };
};
