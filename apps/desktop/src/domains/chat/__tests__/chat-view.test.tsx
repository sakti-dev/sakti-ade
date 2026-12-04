import { fireEvent, render, screen } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { beforeEach, describe, expect, it } from "vitest";

import { ChatView } from "../components/chat-view";
import { resetChat } from "../stores/chat-store";

Object.defineProperty(HTMLElement.prototype, "clientHeight", {
  configurable: true,
  value: 600,
});

const getLog = () => screen.getByRole("log", { name: "Chat" });

describe(ChatView, () => {
  beforeEach(() => {
    resetChat();
    flush();
  });

  it("renders the empty timeline state initially", () => {
    render(() => <ChatView />);

    expect(getLog().textContent).toContain("No messages yet. Start a conversation!");
  });

  it("sends a typed message and clears the input", async () => {
    render(() => <ChatView />);

    const input = screen.getByRole("textbox", {
      name: "Chat input",
    }) as HTMLTextAreaElement;
    fireEvent.input(input, {
      target: { value: "Fix the flaky workspace test" },
    });
    // Solid 2 commits signal writes on a microtask; flush so the send button enables.
    await flush();
    fireEvent.click(screen.getByRole("button", { name: "Send message" }));
    await flush();

    expect(getLog().textContent).toContain("Fix the flaky workspace test");
    expect(input.value).toBe("");
  });

  it("sends a message with Ctrl+Enter", async () => {
    render(() => <ChatView />);

    const input = screen.getByRole("textbox", { name: "Chat input" });
    fireEvent.input(input, { target: { value: "Keyboard sent message" } });
    await flush();
    fireEvent.keyDown(input, { key: "Enter", ctrlKey: true });
    await flush();

    expect(getLog().textContent).toContain("Keyboard sent message");
  });

  it("disables the send button for whitespace-only input", async () => {
    render(() => <ChatView />);

    const input = screen.getByRole("textbox", { name: "Chat input" });
    fireEvent.input(input, { target: { value: "   " } });
    await flush();

    const sendButton = screen.getByRole("button", {
      name: "Send message",
    }) as HTMLButtonElement;
    expect(sendButton.disabled).toBeTruthy();
  });
});
