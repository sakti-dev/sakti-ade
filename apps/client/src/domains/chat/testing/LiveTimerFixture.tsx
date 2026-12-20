import { cleanup, mount, signal } from "nsh";
import { ChatTurn } from "../components/ChatTurn";
import type { ChatTurnModel } from "../model";

function LiveTimerFixture() {
  const turn = signal<ChatTurnModel>({
    id: "turn",
    status: "running",
    author: "Onboarding agent",
    userText: null,
    reply: "",
    stream: [
      {
        seq: 1,
        ts_ms: Date.now(),
        scope: "onboarding",
        id: "mission",
        turn_id: "turn",
        event: { type: "turn_started" },
      },
    ],
  });
  const poll = setInterval(() => turn.update((current) => ({ ...current })), 500);
  cleanup(() => clearInterval(poll));
  return <ChatTurn turn={turn()} />;
}

mount(LiveTimerFixture);
