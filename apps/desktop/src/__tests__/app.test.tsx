import { render, screen } from "@solidjs/testing-library";
import { describe, expect, it } from "vitest";

import { App } from "../app";

describe(App, () => {
  it("renders the Sakti Code heading", () => {
    render(() => <App />);
    expect(screen.getByRole("heading", { name: "Sakti Code" })).toBeTruthy();
  });
});
